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
    modals.settings_page.prune_workspace_feedback(now);
    run_maintenance(market, window_state, workspace, modals, now);
    update_motion_clock(
        window_state,
        workspace,
        modals,
        notifications,
        &market.market_connectivity,
        now,
    );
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

/// Ambient-only mascot surfaces advance the clock at 12.5 FPS (80 ms).
const AMBIENT_MASCOT_CADENCE: Duration = Duration::from_millis(80);

fn update_motion_clock(
    window_state: &mut WindowState,
    workspace: &WorkspaceState,
    modals: &ModalState,
    notifications: &Notifications,
    connectivity: &market_service::MarketConnectivity,
    now: Instant,
) {
    let preference = workspace.effective_motion_preference();
    if preference.is_disabled() || !window_state.is_main_window_visible() {
        return;
    }
    if window_state.startup_loading.is_active() {
        // Startup owns the clock only while its full animation is active.
        // Reduced and hidden splashes stay static, and finished startup never
        // contributes ticking to the trading workspace.
        if preference == data::MotionPreference::Standard {
            window_state.advance_motion_clock(now, true);
        }
        return;
    }
    let fast = fast_decorative_surface_active(workspace, modals, notifications);
    let ambient_due = ambient_mascot_surface_active(workspace, connectivity)
        && now.saturating_duration_since(window_state.motion_clock) >= AMBIENT_MASCOT_CADENCE;
    if fast || ambient_due {
        window_state.advance_motion_clock(now, true);
    }
}

fn fast_decorative_surface_active(
    workspace: &WorkspaceState,
    modals: &ModalState,
    notifications: &Notifications,
) -> bool {
    let dashboard = workspace.active_dashboard();
    let has_pane_toasts = dashboard
        .panes
        .iter()
        .any(|(_, pane)| !pane.notifications.is_empty())
        || dashboard
            .popout
            .values()
            .any(|(panes, _)| panes.iter().any(|(_, pane)| !pane.notifications.is_empty()));
    modals.settings_page.open
        || modals.command_palette.is_open()
        || modals.market_switcher.is_open()
        || workspace.sidebar.active_menu().is_some()
        || !notifications.toasts().is_empty()
        || has_pane_toasts
}

fn ambient_mascot_surface_active(
    workspace: &WorkspaceState,
    connectivity: &market_service::MarketConnectivity,
) -> bool {
    let dashboard = workspace.active_dashboard();
    let reconnecting_overlay = connectivity.overlay_visible()
        && connectivity.connected_count() > 0
        && connectivity.connected_count() < connectivity.expected_count();
    reconnecting_overlay || dashboard.has_decorative_mascot_surface()
}

#[cfg(test)]
fn decorative_surface_active(
    _window_state: &WindowState,
    workspace: &WorkspaceState,
    modals: &ModalState,
    notifications: &Notifications,
    connectivity: &market_service::MarketConnectivity,
) -> bool {
    fast_decorative_surface_active(workspace, modals, notifications)
        || ambient_mascot_surface_active(workspace, connectivity)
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

fn startup_task(
    window_state: &mut WindowState,
    workspace: &mut WorkspaceState,
    market: &MarketServices,
    gex: &GexServices,
    modals: &mut ModalState,
    expected_stream_count: usize,
    now: Instant,
) -> Task<Message> {
    if !window_state.startup_loading.is_active() {
        return Task::none();
    }

    // The snapshot is synchronous. Metadata completion leaves saved panes
    // `Waiting` with placeholder content until later ticks resolve streams and
    // initialize charts, so `dependencies_ready` cannot flap true between
    // metadata completion and chart initialization. The first ready tick
    // completes startup immediately (no minimum-visible or settle delay).
    let snapshot = crate::startup_progress_snapshot(workspace, window_state, market, gex);
    let view_state = snapshot.view_state();
    window_state.startup_loading.animate(
        view_state.progress,
        workspace.effective_motion_preference(),
        window_state.is_main_window_visible(),
        now,
    );
    let startup_completed = window_state
        .startup_loading
        .observe(snapshot.dependencies_ready(), now);
    if !startup_completed {
        return Task::none();
    }

    log::info!(
        "STARTUP Ready | elapsed_ms={} panes={} streams={}",
        now.duration_since(window_state.startup_loading.started_at)
            .as_millis(),
        snapshot.pane_count,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connector::ResolvedStream,
        layout::presets::WorkspacePreset,
        modal::{
            LayoutManager, command_palette::CommandPalette, market_switcher::MarketSwitcher,
            network_editor::NetworkEditor,
        },
        screen::dashboard::{Sidebar, tickers_table::TickersTable},
        windowing::WindowingMode,
    };
    use data::layout::pane::ContentKind;
    use exchange::{
        Ticker, TickerInfo,
        adapter::{AdapterHandles, Exchange, StreamKind, Venue},
    };

    fn test_window_state(now: Instant) -> WindowState {
        let window = crate::window::Window::new(crate::window::Id::unique());
        let mut startup_loading = crate::StartupLoading::new();
        startup_loading.observe(true, now);
        WindowState {
            main_window: window,
            windowing_mode: WindowingMode::SingleWindowEmbedded,
            startup_loading,
            startup_main_window_target: crate::StartupMainWindowTarget {
                position: crate::window::Position::Centered,
                size: crate::window::default_size(),
            },
            main_window_width: 1280.0,
            main_window_height: 720.0,
            main_window_minimized: false,
            motion_clock: now,
            closing_startup_window: None,
            #[cfg(target_os = "windows")]
            closing_main_window: false,
        }
    }

    fn test_workspace(full_uninitialized: bool) -> WorkspaceState {
        let client = reqwest::Client::new();
        let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        let (tickers_table, _task) = TickersTable::new(handles, data::MarketMetadata::default());
        let mut layout_manager = LayoutManager::new();
        if full_uninitialized {
            let btc = TickerInfo::new(
                Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                0.01,
                0.001,
                None,
            );
            let id = layout_manager.layouts[0].id.unique;
            let dashboard = crate::layout::dashboard_from_data(
                WorkspacePreset::FullWorkspace.build_dashboard(Some(btc)),
                id,
            )
            .with_workspace_market(Some(btc));
            layout_manager.get_mut(id).unwrap().dashboard = dashboard;
        }
        WorkspaceState {
            layout_manager,
            sidebar: Sidebar {
                state: data::Sidebar::default(),
                tickers_table,
            },
            save_state_enabled: false,
            theme: data::Theme::default(),
            favorite_drawing_tools: Vec::new(),
            auto_save_workspaces: true,
            restore_last_workspace: true,
            motion_preference: None,
            os_reduced_motion: false,
        }
    }

    fn live_workspace() -> WorkspaceState {
        let mut workspace = test_workspace(true);
        let btc = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let dashboard = workspace.active_dashboard_mut();
        for (_, pane) in dashboard.panes.iter_mut() {
            let streams = pane.set_content_and_streams(vec![btc], ContentKind::CandlestickChart);
            pane.streams = ResolvedStream::Ready(streams);
        }
        workspace
    }

    fn test_modals() -> ModalState {
        let network = data::Network::default();
        ModalState {
            command_palette: CommandPalette::default(),
            market_switcher: MarketSwitcher::new(),
            confirm_dialog: None,
            startup_warning: None,
            network_editor: NetworkEditor::new(&network),
            debug_terminal: crate::debug_terminal::State::new(false),
            settings_page: crate::screen::settings_page::SettingsPageState::default(),
        }
    }

    #[test]
    fn decorative_surface_active_tracks_only_visible_animated_surfaces() {
        let now = Instant::now();
        let window = test_window_state(now);
        let modals = test_modals();
        let notifications = Notifications::new();
        let idle_connectivity = market_service::MarketConnectivity::new();

        let live = live_workspace();
        assert!(
            !decorative_surface_active(&window, &live, &modals, &notifications, &idle_connectivity,),
            "live trading panes must not advance decorative motion"
        );

        let starter = test_workspace(false);
        assert!(decorative_surface_active(
            &window,
            &starter,
            &modals,
            &notifications,
            &idle_connectivity,
        ));

        let connecting = test_workspace(true);
        assert!(decorative_surface_active(
            &window,
            &connecting,
            &modals,
            &notifications,
            &idle_connectivity,
        ));

        let mut settings_modals = test_modals();
        settings_modals.settings_page.open = true;
        assert!(decorative_surface_active(
            &window,
            &live,
            &settings_modals,
            &notifications,
            &idle_connectivity,
        ));

        let mut toast_notifications = Notifications::new();
        toast_notifications.push(crate::widget::toast::Toast::info("Saved"));
        assert!(decorative_surface_active(
            &window,
            &live,
            &modals,
            &toast_notifications,
            &idle_connectivity,
        ));

        let btc = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let eth = TickerInfo::new(
            Ticker::new("ETHUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );
        let streams = [
            StreamKind::Trades { ticker_info: btc },
            StreamKind::Trades { ticker_info: eth },
        ];
        let mut reconnecting = market_service::MarketConnectivity::new();
        reconnecting.sync_expected(&streams, now);
        reconnecting.record_connected(&streams[..1], now + Duration::from_millis(10));
        reconnecting.tick(now + Duration::from_secs(2));
        assert!(reconnecting.overlay_visible());
        assert_eq!(reconnecting.connected_count(), 1);
        assert_eq!(reconnecting.expected_count(), 2);
        assert!(decorative_surface_active(
            &window,
            &live,
            &modals,
            &notifications,
            &reconnecting,
        ));

        let mut offline = market_service::MarketConnectivity::new();
        offline.sync_expected(&streams, now);
        offline.tick(now + Duration::from_secs(2));
        assert!(offline.overlay_visible());
        assert_eq!(offline.connected_count(), 0);
        assert!(!decorative_surface_active(
            &window,
            &live,
            &modals,
            &notifications,
            &offline,
        ));
    }

    #[test]
    fn ambient_mascot_surfaces_throttle_motion_clock_while_live_workspaces_do_not_advance() {
        let start = Instant::now();
        let mut window = test_window_state(start);
        let modals = test_modals();
        let notifications = Notifications::new();
        let idle_connectivity = market_service::MarketConnectivity::new();
        let starter = test_workspace(false);

        for elapsed_ms in [16u64, 32, 64, 79] {
            let now = start + Duration::from_millis(elapsed_ms);
            update_motion_clock(
                &mut window,
                &starter,
                &modals,
                &notifications,
                &idle_connectivity,
                now,
            );
            assert_eq!(
                window.motion_clock, start,
                "ambient mascot must not advance before 80 ms ({elapsed_ms} ms)"
            );
        }

        let first_tick = start + Duration::from_millis(80);
        update_motion_clock(
            &mut window,
            &starter,
            &modals,
            &notifications,
            &idle_connectivity,
            first_tick,
        );
        assert_eq!(window.motion_clock, first_tick);

        let before_next = first_tick + Duration::from_millis(79);
        update_motion_clock(
            &mut window,
            &starter,
            &modals,
            &notifications,
            &idle_connectivity,
            before_next,
        );
        assert_eq!(window.motion_clock, first_tick);

        let next_tick = first_tick + Duration::from_millis(80);
        update_motion_clock(
            &mut window,
            &starter,
            &modals,
            &notifications,
            &idle_connectivity,
            next_tick,
        );
        assert_eq!(window.motion_clock, next_tick);

        let live = live_workspace();
        let live_clock = next_tick;
        let live_now = live_clock + Duration::from_millis(500);
        update_motion_clock(
            &mut window,
            &live,
            &modals,
            &notifications,
            &idle_connectivity,
            live_now,
        );
        assert_eq!(
            window.motion_clock, live_clock,
            "active trading workspaces must never advance the motion clock"
        );

        let mut fast_modals = test_modals();
        fast_modals.settings_page.open = true;
        let fast_now = live_now + Duration::from_millis(16);
        update_motion_clock(
            &mut window,
            &live,
            &fast_modals,
            &notifications,
            &idle_connectivity,
            fast_now,
        );
        assert_eq!(
            window.motion_clock, fast_now,
            "fast decorative surfaces must keep the normal tick cadence"
        );
    }

    #[test]
    fn startup_motion_clock_only_advances_in_standard_visible_mode_and_stops_after_finish() {
        let start = Instant::now();
        let modals = test_modals();
        let notifications = Notifications::new();
        let idle_connectivity = market_service::MarketConnectivity::new();
        let mut workspace = live_workspace();
        workspace.motion_preference = Some(data::MotionPreference::Standard);

        let mut window = test_window_state(start);
        window.startup_loading = crate::StartupLoading::new();

        let standard_tick = start + Duration::from_millis(16);
        update_motion_clock(
            &mut window,
            &workspace,
            &modals,
            &notifications,
            &idle_connectivity,
            standard_tick,
        );
        assert_eq!(
            window.motion_clock, standard_tick,
            "standard visible startup must advance the clock every tick"
        );

        workspace.motion_preference = Some(data::MotionPreference::Reduced);
        let reduced_tick = standard_tick + Duration::from_millis(16);
        update_motion_clock(
            &mut window,
            &workspace,
            &modals,
            &notifications,
            &idle_connectivity,
            reduced_tick,
        );
        assert_eq!(
            window.motion_clock, standard_tick,
            "reduced-motion startup must not tick the animation clock"
        );
        assert!(window.startup_loading.is_active());

        workspace.motion_preference = Some(data::MotionPreference::Disabled);
        let disabled_tick = reduced_tick + Duration::from_millis(16);
        update_motion_clock(
            &mut window,
            &workspace,
            &modals,
            &notifications,
            &idle_connectivity,
            disabled_tick,
        );
        assert_eq!(window.motion_clock, standard_tick);

        workspace.motion_preference = Some(data::MotionPreference::Standard);
        window.main_window_minimized = true;
        let hidden_tick = disabled_tick + Duration::from_millis(16);
        update_motion_clock(
            &mut window,
            &workspace,
            &modals,
            &notifications,
            &idle_connectivity,
            hidden_tick,
        );
        assert_eq!(
            window.motion_clock, standard_tick,
            "hidden startup window must stay static"
        );
        window.main_window_minimized = false;

        assert!(window.startup_loading.observe(true, hidden_tick));
        let finished_tick = hidden_tick + Duration::from_millis(32);
        update_motion_clock(
            &mut window,
            &workspace,
            &modals,
            &notifications,
            &idle_connectivity,
            finished_tick,
        );
        assert_eq!(
            window.motion_clock, standard_tick,
            "finished startup must contribute zero animation ticking"
        );
    }
}
