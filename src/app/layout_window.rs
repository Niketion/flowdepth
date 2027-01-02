//! Window lifecycle, layout persistence, dashboard message routing and templates.

use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::sync::Arc;

#[cfg(target_os = "windows")]
use crate::app::state::DockingState;
use crate::app::state::{WindowState, WorkspaceState};
#[cfg(target_os = "windows")]
use crate::widget::toast::Toast;
use crate::{
    Message, connector, debug_terminal, modal,
    notify::Notifications,
    screen::{self, dashboard},
    window,
};
use data::layout::WindowSpec;
use iced::Task;

#[cfg(test)]
pub(crate) use crate::app::persistence::serialized_layouts;
pub(crate) use crate::app::persistence::{
    RestartOutcome, SaveStateContext, auto_save_workspace_task, handle_exit_requested,
    handle_restart_requested, handle_save_state_requested,
};
pub(crate) use crate::app::workspace_ops::{
    handle_apply_volume_size_unit, handle_layouts, handle_market_switcher,
    handle_template_exported, handle_template_imported, handle_theme_selected,
};

fn debug_window_label(
    window_state: &WindowState,
    workspace: &WorkspaceState,
    debug_terminal: &debug_terminal::State,
    id: window::Id,
) -> &'static str {
    if id == window_state.main_window.id {
        "main"
    } else if debug_terminal.is_window(id) {
        "debug_terminal"
    } else if workspace.active_dashboard().popout.contains_key(&id) {
        "popout"
    } else {
        "unknown"
    }
}

pub(crate) fn handle_window_event(
    window_state: &mut WindowState,
    #[cfg(target_os = "windows")] docking: &mut DockingState,
    workspace: &mut WorkspaceState,
    debug_terminal: &mut debug_terminal::State,
    event: window::Event,
) -> Task<Message> {
    match event {
        #[cfg(target_os = "windows")]
        window::Event::Opened(id) => {
            if window_state.windowing_mode.allows_native_popout()
                && !window_state.closing_main_window
                && let Some((popup, _)) = workspace.active_dashboard().popout.get(&id)
            {
                return window::docking::watch(id, popup.len() == 1, Message::DockPopout);
            }
        }
        window::Event::CloseRequested(window) => {
            if debug_terminal.on_window_closed(window) {
                return window::close(window);
            }

            let main_window = window_state.main_window.id;
            #[cfg(target_os = "windows")]
            if window == main_window {
                window_state.closing_main_window = true;
                window::docking::forget_main();
            }
            let startup_active = window_state.startup_loading.is_active();
            if startup_active {
                let windows = match window_state.startup_main_window_target.position {
                    window::Position::Specific(position) => HashMap::from([(
                        main_window,
                        WindowSpec::from((
                            &position,
                            &window_state.startup_main_window_target.size,
                        )),
                    )]),
                    window::Position::Centered
                    | window::Position::Default
                    | window::Position::SpecificWith(_) => HashMap::new(),
                };
                return Task::done(Message::ExitRequested(windows));
            }
            #[cfg(target_os = "windows")]
            if window != main_window
                && let Some(pane) = workspace.active_dashboard().docking_pane_id(window)
            {
                docking.retry_docks.retain(|(id, _), _| *id != pane);
            }
            let dashboard = workspace.active_dashboard_mut();

            if window != main_window {
                dashboard.popout.remove(&window);
                if dashboard.focus.is_some_and(|(id, _)| id == window) {
                    dashboard.focus = None;
                }
                return window::close(window);
            }

            let mut active_windows = dashboard
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(main_window);

            return window::collect_window_specs(active_windows, Message::ExitRequested);
        }
        window::Event::Closed(id) => {
            if window_state.closing_startup_window == Some(id) {
                window_state.closing_startup_window = None;
            }
        }
        window::Event::Resized(id, size) => {
            if id == window_state.main_window.id {
                window_state.main_window_width = size.width;
                window_state.main_window_height = size.height;
                window_state.main_window_minimized = size.width <= 0.0 || size.height <= 0.0;
            }
        }
        window::Event::Focused(id) => {
            if id == window_state.main_window.id {
                window_state.main_window_minimized = false;
            }
            if crate::DEBUG_WINDOW_DIAGNOSTICS {
                log::debug!(
                    "[window] Focused: id={:?} ({})",
                    id,
                    debug_window_label(window_state, workspace, debug_terminal, id)
                );
            }
        }
        window::Event::Unfocused(id) => {
            if crate::DEBUG_WINDOW_DIAGNOSTICS {
                log::debug!(
                    "[window] Unfocused: id={:?} ({})",
                    id,
                    debug_window_label(window_state, workspace, debug_terminal, id)
                );
            }
        }
    }
    Task::none()
}

#[cfg(target_os = "windows")]
pub(crate) fn dock_receiver_active(
    window_state: &WindowState,
    workspace: &WorkspaceState,
    confirm_dialog: Option<&screen::ConfirmDialog<Message>>,
    command_palette_open: bool,
) -> bool {
    window_state.windowing_mode.allows_native_popout()
        && !window_state.closing_main_window
        && !window_state.startup_loading.is_active()
        && workspace.sidebar.active_menu().is_none()
        && confirm_dialog.is_none()
        && !command_palette_open
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_dock_popout(
    window_state: &WindowState,
    docking: &mut DockingState,
    workspace: &mut WorkspaceState,
    drop: window::docking::ConfirmedDrop,
) -> Task<Message> {
    use window::docking::Destination;

    if window_state.closing_main_window
        || !window_state.windowing_mode.allows_native_popout()
        || docking.pending_docks.contains_key(&drop.popup)
    {
        return Task::none();
    }
    match drop.destination {
        Destination::Local(main) if main == window_state.main_window.id => workspace
            .active_dashboard_mut()
            .dock_popout(main, drop.popup, drop.zone)
            .map(|event| Message::Dashboard {
                layout_id: None,
                event,
            }),
        Destination::Local(_) => Task::none(),
        Destination::Peer(remote) => {
            use window::docking::peer::{Offer, send};

            let Some(layout) = workspace
                .layout_manager
                .active_layout_id()
                .map(|id| id.unique)
            else {
                return Task::none();
            };
            let Some((pane_id, pane)) =
                workspace.active_dashboard().export_docking_pane(drop.popup)
            else {
                return Task::none();
            };
            if docking
                .pending_docks
                .values()
                .any(|pending| pending.pane == pane_id)
            {
                return Task::none();
            }
            let offer = docking
                .retry_docks
                .remove(&(pane_id, remote))
                .unwrap_or_else(|| Arc::new(Offer::new(remote, drop.zone, pane)));
            docking.pending_docks.insert(
                drop.popup,
                crate::PendingDock {
                    layout,
                    pane: pane_id,
                    remote,
                    offer: Arc::clone(&offer),
                },
            );
            Task::perform(send(remote, offer), move |result| {
                Message::DockPeerResult(drop.popup, result.map_err(|error| error.to_string()))
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_dock_peer_offer(
    window_state: &WindowState,
    docking: &mut DockingState,
    workspace: &mut WorkspaceState,
    confirm_dialog: Option<&screen::ConfirmDialog<Message>>,
    command_palette_open: bool,
    incoming: window::docking::peer::Incoming,
) -> Task<Message> {
    use window::docking::peer::Receipt;

    let Some(reply) = incoming.take_reply() else {
        return Task::none();
    };
    let offer = Arc::unwrap_or_clone(incoming.offer);
    let active_layout = workspace
        .layout_manager
        .active_layout_id()
        .map(|id| id.unique);
    let can_import = dock_receiver_active(
        window_state,
        workspace,
        confirm_dialog,
        command_palette_open,
    );
    let main = window_state.main_window.id;
    let receipt = docking.dock_receipts.import(offer.id, || {
        let layout = active_layout
            .filter(|id| can_import && window::docking::peer::stamp(*id) == offer.layout)?;
        let dashboard = workspace.layout_manager.mut_dashboard(layout)?;
        let minimum = dashboard.docking_minimum()?;
        if !window::docking::accepts_peer(offer.layout, offer.zone, minimum) {
            return None;
        }
        dashboard
            .import_docking_pane(main, offer.zone, offer.pane)
            .map(|task| (layout, task))
    });
    let accepted = !matches!(receipt, Receipt::Rejected);
    if reply.send(accepted).is_err() && accepted {
        log::warn!("WINDOW DockPeerReceiptLost | side=destination");
    }
    if let Receipt::Imported((layout, task)) = receipt {
        log::info!(
            "WINDOW DockPeerAccepted | side=destination zone={:?}",
            offer.zone
        );
        return task.map(move |event| Message::Dashboard {
            layout_id: Some(layout),
            event,
        });
    }
    Task::none()
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_dock_peer_result(
    window_state: &WindowState,
    docking: &mut DockingState,
    workspace: &mut WorkspaceState,
    notifications: &mut Notifications,
    window: window::Id,
    result: Result<bool, String>,
) -> Task<Message> {
    let Some(crate::PendingDock {
        layout,
        pane,
        remote,
        offer,
    }) = docking.pending_docks.remove(&window)
    else {
        return Task::none();
    };
    if matches!(result, Ok(true)) {
        let main = window_state.main_window.id;
        if let Some(dashboard) = workspace.layout_manager.mut_dashboard(layout) {
            log::info!("WINDOW DockPeerAccepted | side=source");
            if let Some(task) = dashboard.close_exported_pane(main, pane, &offer.pane) {
                docking.retry_docks.retain(|(id, _), _| *id != pane);
                return task.map(move |event| Message::Dashboard {
                    layout_id: Some(layout),
                    event,
                });
            }
            notifications.push(Toast::warn(
                "The pane was merged. The popout is still open because its configuration changed during the transfer.",
            ));
        }
    } else {
        if !workspace
            .layout_manager
            .mut_dashboard(layout)
            .is_some_and(|dashboard| dashboard.has_docking_pane(pane))
        {
            return Task::none();
        }
        if let Err(error) = result {
            docking.retry_docks.insert((pane, remote), offer);
            log::warn!("WINDOW DockPeerUnconfirmed | error={error}");
            notifications.push(Toast::warn(
                "Could not confirm the merge. The popout is still open. You can retry on the same window.",
            ));
        } else {
            notifications.push(Toast::warn(
                "The other window could not merge this pane. The popout is still open.",
            ));
        }
    }
    Task::none()
}

pub(crate) fn handle_go_back(
    workspace: &mut WorkspaceState,
    confirm_dialog: &mut Option<screen::ConfirmDialog<Message>>,
    market_switcher: &mut modal::market_switcher::MarketSwitcher,
    main_window: window::Id,
) -> Task<Message> {
    if confirm_dialog.is_some() {
        *confirm_dialog = None;
    } else if market_switcher.handle_escape() {
        return Task::none();
    } else if workspace
        .sidebar
        .is_menu_active(data::sidebar::Menu::Layout)
    {
        if workspace.layout_manager.handle_escape() {
            return Task::none();
        }
        workspace.sidebar.set_menu(None);
        workspace.layout_manager.reset_switcher_state();
    } else if workspace.sidebar.active_menu().is_some() {
        workspace.sidebar.set_menu(None);
    } else if workspace.active_dashboard_mut().go_back(main_window) {
        return Task::none();
    } else if workspace.active_dashboard().focus.is_some() {
        workspace.active_dashboard_mut().focus = None;
    } else {
        workspace.sidebar.hide_tickers_table();
    }
    Task::none()
}

pub(crate) fn handle_dashboard_message(
    window_state: &WindowState,
    #[cfg(target_os = "windows")] docking: &DockingState,
    workspace: &mut WorkspaceState,
    data_sources: &connector::client::DataSources,
    notifications: &mut Notifications,
    id: Option<uuid::Uuid>,
    msg: dashboard::Message,
) -> Task<Message> {
    #[cfg(target_os = "windows")]
    if let dashboard::Message::Pane(window, dashboard::pane::Message::Merge(_)) = &msg
        && docking.pending_docks.contains_key(window)
    {
        return Task::none();
    }
    let Some(active_layout) = workspace.layout_manager.active_layout_id() else {
        log::error!("No active layout to handle dashboard message");
        return Task::none();
    };

    let main_window = window_state.main_window;
    let layout_id = id.unwrap_or(active_layout.unique);
    if let Some(dashboard) = workspace.layout_manager.mut_dashboard(layout_id) {
        let (main_task, event) = dashboard.update(
            msg,
            &main_window,
            &layout_id,
            data_sources,
            window_state.windowing_mode,
        );

        let additional_task = match event {
            Some(dashboard::Event::Notification(toast)) => {
                notifications.push(toast);
                Task::none()
            }
            Some(dashboard::Event::ResolveStreams { pane_id, streams }) => {
                let tickers_info = workspace.sidebar.tickers_info();

                let resolver = |t: &exchange::Ticker| tickers_info.get(t).and_then(|opt| *opt);
                let resolved_streams = dashboard
                    .resolve_tape_streams(main_window.id, pane_id, &streams, resolver)
                    .unwrap_or_else(|| {
                        streams
                            .into_iter()
                            .try_fold(vec![], |mut acc, persist| {
                                acc.extend(persist.into_stream_kinds(resolver)?);
                                Ok(acc)
                            })
                            .map(|resolved| {
                                if resolved.is_empty() {
                                    Task::none()
                                } else {
                                    dashboard.resolve_streams(main_window.id, pane_id, resolved)
                                }
                            })
                    });

                match resolved_streams {
                    Ok(task) => task.map(move |msg| Message::Dashboard {
                        layout_id: None,
                        event: msg,
                    }),
                    Err(err) => {
                        if workspace.sidebar.is_metadata_loading() {
                            log::debug!(
                                "Deferring stream resolution for pane {pane_id}: metadata still loading ({err})"
                            );
                        } else {
                            log::debug!("Blocking streams for pane {pane_id}: {err}");
                            dashboard.block_streams(
                                main_window.id,
                                pane_id,
                                format!("Metadata not available: {err}"),
                            );
                        }
                        Task::none()
                    }
                }
            }
            Some(dashboard::Event::RequestPalette) => {
                let theme = workspace.theme.0.clone();

                let main_window = window_state.main_window.id;
                workspace
                    .active_dashboard_mut()
                    .theme_updated(main_window, &theme);

                Task::none()
            }
            Some(dashboard::Event::ToggleFavoriteDrawingTool(tool)) => {
                let _ = data::chart::kline::drawing::toggle_favorite_drawing_tool(
                    &mut workspace.favorite_drawing_tools,
                    tool,
                );
                let favorites = workspace.favorite_drawing_tools.clone();
                for dashboard in workspace.layout_manager.iter_dashboards_mut() {
                    dashboard.sync_favorite_drawing_tools(&favorites);
                }
                Task::none()
            }
            Some(dashboard::Event::ToggleFavoriteTicker(ticker)) => {
                workspace
                    .sidebar
                    .tickers_table
                    .update(dashboard::tickers_table::Message::FavoriteTicker(ticker));
                Task::none()
            }
            None => Task::none(),
        };

        return main_task
            .map(move |msg| Message::Dashboard {
                layout_id: Some(layout_id),
                event: msg,
            })
            .chain(additional_task);
    }
    Task::none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{WindowState, WorkspaceState};
    use crate::layout::presets::WorkspacePreset;
    use crate::layout::{self, Layout, LayoutId};
    use crate::modal::layout_manager::{self, LayoutManager};
    use crate::modal::pane::mini_tickers_list::{self, RowSelection};
    use crate::screen::dashboard::tickers_table::TickersTable;
    use crate::screen::dashboard::{Dashboard, Sidebar};
    use crate::widget::column_drag;
    use data::chart::kline::drawing::{Drawing, DrawingGeometry};
    use data::layout::WorkspaceTemplateId;
    use data::layout::pane::MarketSource;
    use exchange::unit::Price;
    use exchange::{Ticker, TickerInfo, adapter::Exchange};
    use uuid::Uuid;

    #[test]
    fn closed_startup_window_event_clears_closing_window_reference() {
        let handles = test_handles();
        let mut workspace = test_workspace(LayoutManager::new(), &handles);
        let mut window_state = test_window_state();
        let mut debug_terminal = crate::debug_terminal::State::new(false);
        #[cfg(target_os = "windows")]
        let mut docking = DockingState::default();
        let startup_id = crate::window::Id::unique();
        window_state.closing_startup_window = Some(startup_id);

        let _ = handle_window_event(
            &mut window_state,
            #[cfg(target_os = "windows")]
            &mut docking,
            &mut workspace,
            &mut debug_terminal,
            crate::window::Event::Closed(crate::window::Id::unique()),
        );
        assert_eq!(window_state.closing_startup_window, Some(startup_id));

        let _ = handle_window_event(
            &mut window_state,
            #[cfg(target_os = "windows")]
            &mut docking,
            &mut workspace,
            &mut debug_terminal,
            crate::window::Event::Closed(startup_id),
        );
        assert_eq!(window_state.closing_startup_window, None);
    }

    fn test_handles() -> exchange::adapter::AdapterHandles {
        exchange::adapter::AdapterHandles::spawn_venues(
            &reqwest::Client::new(),
            std::iter::empty::<exchange::adapter::Venue>(),
            None,
        )
    }

    fn ticker_info(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    fn test_window_state() -> WindowState {
        WindowState {
            main_window: crate::window::Window::new(crate::window::Id::unique()),
            windowing_mode: crate::windowing::WindowingMode::SingleWindowEmbedded,
            startup_loading: crate::StartupLoading::new(),
            startup_main_window_target: crate::StartupMainWindowTarget {
                position: crate::window::Position::Centered,
                size: crate::window::default_size(),
            },
            main_window_width: 1280.0,
            main_window_height: 720.0,
            main_window_minimized: false,
            motion_clock: std::time::Instant::now(),
            closing_startup_window: None,
            #[cfg(target_os = "windows")]
            closing_main_window: false,
        }
    }

    fn test_workspace(
        layout_manager: LayoutManager,
        handles: &exchange::adapter::AdapterHandles,
    ) -> WorkspaceState {
        let (tickers_table, _task) =
            TickersTable::new(handles.clone(), data::MarketMetadata::default());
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

    fn pane_ids(dashboard: &Dashboard) -> Vec<Uuid> {
        let mut ids = dashboard
            .panes
            .iter()
            .map(|(_, state)| state.unique_id())
            .collect::<Vec<_>>();
        for (panes, _) in dashboard.popout.values() {
            ids.extend(panes.iter().map(|(_, state)| state.unique_id()));
        }
        ids.sort();
        ids
    }

    fn stream_ticker(stream: &data::stream::PersistStreamKind) -> exchange::Ticker {
        match stream {
            data::stream::PersistStreamKind::Kline { ticker, .. }
            | data::stream::PersistStreamKind::Trades { ticker } => *ticker,
            data::stream::PersistStreamKind::Depth(depth)
            | data::stream::PersistStreamKind::DepthAndTrades(depth) => depth.ticker,
        }
    }

    struct PaneMarketEntry {
        source: MarketSource,
        tickers: Vec<exchange::Ticker>,
        is_comparison: bool,
    }

    fn collect_pane_markets(pane: &data::Pane, out: &mut Vec<PaneMarketEntry>) {
        match pane {
            data::Pane::Split { a, b, .. } => {
                collect_pane_markets(a, out);
                collect_pane_markets(b, out);
            }
            data::Pane::KlineChart {
                stream_type,
                settings,
                ..
            }
            | data::Pane::HeatmapChart {
                stream_type,
                settings,
                ..
            }
            | data::Pane::ShaderHeatmap {
                stream_type,
                settings,
                ..
            }
            | data::Pane::TimeAndSales {
                stream_type,
                settings,
                ..
            }
            | data::Pane::Ladder {
                stream_type,
                settings,
                ..
            } => out.push(PaneMarketEntry {
                source: settings.market_source,
                tickers: stream_type.iter().map(stream_ticker).collect(),
                is_comparison: false,
            }),
            data::Pane::ComparisonChart {
                stream_type,
                settings,
                ..
            } => out.push(PaneMarketEntry {
                source: settings.market_source,
                tickers: stream_type.iter().map(stream_ticker).collect(),
                is_comparison: true,
            }),
            data::Pane::GexChart {
                liquidity_reference,
                settings,
                ..
            } => out.push(PaneMarketEntry {
                source: settings.market_source,
                tickers: liquidity_reference.iter().map(|info| info.ticker).collect(),
                is_comparison: false,
            }),
            data::Pane::NewsTracker { .. } | data::Pane::Starter { .. } => {}
        }
    }

    fn btc_drawing() -> Drawing {
        Drawing {
            id: 7,
            geometry: DrawingGeometry::HorizontalLine {
                price: Price::from_f64(60_000.0),
            },
            style: Default::default(),
            visible: true,
        }
    }

    fn prepare_full_workspace_btc(dashboard: &mut data::Dashboard, drawing: &Drawing) {
        fn walk(
            pane: &mut data::Pane,
            drawing: &Drawing,
            drawing_added: &mut bool,
            independent_added: &mut bool,
        ) {
            match pane {
                data::Pane::Split { a, b, .. } => {
                    walk(a, drawing, drawing_added, independent_added);
                    walk(b, drawing, drawing_added, independent_added);
                }
                data::Pane::KlineChart {
                    kind: data::chart::KlineChartKind::Candles,
                    drawings,
                    settings,
                    ..
                } if !*drawing_added && settings.market_source == MarketSource::Workspace => {
                    *drawings = vec![drawing.clone()];
                    *drawing_added = true;
                }
                data::Pane::Ladder { settings, .. } if !*independent_added => {
                    settings.market_source = MarketSource::Independent;
                    *independent_added = true;
                }
                _ => {}
            }
        }

        let mut drawing_added = false;
        let mut independent_added = false;
        walk(
            &mut dashboard.pane,
            drawing,
            &mut drawing_added,
            &mut independent_added,
        );
        assert!(drawing_added, "workspace must contain a BTC drawing");
        assert!(
            independent_added,
            "workspace must contain an independent pane"
        );
    }

    fn state_round_trip(workspace: &WorkspaceState) -> (data::State, layout::SavedState) {
        let state = data::State::from_parts(
            serialized_layouts(workspace),
            data::Theme::default(),
            None,
            data::UserTimezone::default(),
            data::Sidebar::default(),
            data::ScaleFactor::default(),
            data::AudioStream::default(),
            data::Network::default(),
            exchange::SizeUnit::Base,
            false,
            false,
        )
        .with_workspace_preferences(
            workspace.auto_save_workspaces,
            workspace.restore_last_workspace,
        );
        let json = serde_json::to_string(&state).expect("serialize saved state");
        let reloaded: data::State = serde_json::from_str(&json).expect("reload saved state");
        let restored = layout::saved_state_from_config(reloaded.clone());
        (reloaded, restored)
    }

    #[test]
    fn duplicate_with_market_isolates_panes_drawings_and_persists() {
        let handles = test_handles();
        let btc = ticker_info("BTCUSDT");
        let eth = ticker_info("ETHUSDT");
        let drawing = btc_drawing();
        let original_id = Uuid::new_v4();
        let mut saved_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(Some(btc));
        prepare_full_workspace_btc(&mut saved_dashboard, &drawing);
        let original_dashboard = layout::dashboard_from_data(saved_dashboard, original_id);
        let original_pane_ids = pane_ids(&original_dashboard);
        let original_name = "Full Workspace - BTC".to_string();
        let manager = LayoutManager::from_config(
            vec![Layout {
                id: LayoutId {
                    unique: original_id,
                    name: original_name.clone(),
                },
                market: Some(btc.ticker),
                template_source: Some(WorkspaceTemplateId::FullWorkspace),
                dashboard: original_dashboard,
            }],
            Some(LayoutId {
                unique: original_id,
                name: original_name.clone(),
            }),
        );
        let mut workspace = test_workspace(manager, &handles);
        workspace.auto_save_workspaces = false;
        workspace.restore_last_workspace = false;
        let window_state = test_window_state();
        let mut notifications = Notifications::new();

        let _ = handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            layout_manager::Message::ToggleMarketPicker(original_id),
        );
        let _ = handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            layout_manager::Message::MarketPicker(mini_tickers_list::Message::RowSelected(
                RowSelection::Switch(eth),
            )),
        );

        assert_eq!(workspace.layout_manager.layouts.len(), 2);
        let original = workspace
            .layout_manager
            .get(original_id)
            .expect("original workspace");
        assert_eq!(original.id.name, original_name);
        assert_eq!(original.market, Some(btc.ticker));
        assert_eq!(
            original.template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert_eq!(pane_ids(&original.dashboard), original_pane_ids);
        let original_data = data::Dashboard::from(&original.dashboard);
        fn assert_original_btc_drawing(pane: &data::Pane, drawing: &Drawing) {
            match pane {
                data::Pane::Split { a, b, .. } => {
                    assert_original_btc_drawing(a, drawing);
                    assert_original_btc_drawing(b, drawing);
                }
                data::Pane::KlineChart {
                    kind: data::chart::KlineChartKind::Candles,
                    drawings,
                    settings,
                    ..
                } if settings.market_source == MarketSource::Workspace => {
                    assert_eq!(drawings, &vec![drawing.clone()]);
                }
                _ => {}
            }
        }
        assert_original_btc_drawing(&original_data.pane, &drawing);
        let mut original_markets = Vec::new();
        collect_pane_markets(&original_data.pane, &mut original_markets);
        let expected_original_secondary =
            crate::layout::presets::comparison_secondary_ticker(btc.ticker);
        assert_eq!(expected_original_secondary, Some(eth.ticker));
        let mut original_comparison_seen = 0usize;
        for entry in &original_markets {
            if entry.is_comparison {
                assert_eq!(entry.tickers, vec![btc.ticker, eth.ticker]);
                original_comparison_seen += 1;
            } else {
                assert!(!entry.tickers.is_empty());
                assert!(entry.tickers.iter().all(|ticker| *ticker == btc.ticker));
            }
        }
        assert_eq!(original_comparison_seen, 1);

        let duplicate = workspace
            .layout_manager
            .layouts
            .iter()
            .find(|layout| layout.id.unique != original_id)
            .expect("duplicated workspace");
        let duplicate_id = duplicate.id.unique;
        assert_ne!(duplicate_id, original_id);
        assert_eq!(duplicate.id.name, "Full Workspace - ETH");
        assert_eq!(duplicate.market, Some(eth.ticker));
        assert_eq!(
            duplicate.template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert_eq!(
            workspace
                .layout_manager
                .active_layout_id()
                .map(|layout| layout.unique),
            Some(duplicate_id)
        );
        let duplicate_pane_ids = pane_ids(&duplicate.dashboard);
        assert_eq!(duplicate_pane_ids.len(), original_pane_ids.len());
        assert!(
            duplicate_pane_ids
                .iter()
                .all(|pane_id| !original_pane_ids.contains(pane_id))
        );

        let duplicate_data = data::Dashboard::from(&duplicate.dashboard);
        let mut duplicate_markets = Vec::new();
        collect_pane_markets(&duplicate_data.pane, &mut duplicate_markets);
        fn assert_duplicate_data(pane: &data::Pane, btc: exchange::Ticker) {
            match pane {
                data::Pane::Split { a, b, .. } => {
                    assert_duplicate_data(a, btc);
                    assert_duplicate_data(b, btc);
                }
                data::Pane::KlineChart {
                    kind: data::chart::KlineChartKind::Candles,
                    drawings,
                    drawings_by_ticker,
                    settings,
                    ..
                } if settings.market_source == MarketSource::Workspace => {
                    assert!(drawings.is_empty(), "workspace drawings must be isolated");
                    assert!(drawings_by_ticker.is_empty());
                }
                data::Pane::Ladder {
                    stream_type,
                    settings,
                    ..
                } if settings.market_source == MarketSource::Independent => {
                    let tickers: Vec<_> = stream_type.iter().map(stream_ticker).collect();
                    assert!(!tickers.is_empty());
                    assert!(tickers.iter().all(|ticker| *ticker == btc));
                }
                _ => {}
            }
        }
        assert_duplicate_data(&duplicate_data.pane, btc.ticker);
        let mut independent_seen = false;
        let mut workspace_seen = 0usize;
        let mut comparison_seen = 0usize;
        let expected_secondary = crate::layout::presets::comparison_secondary_ticker(eth.ticker);
        assert_eq!(expected_secondary, Some(btc.ticker));
        for entry in &duplicate_markets {
            match entry.source {
                MarketSource::Independent => {
                    independent_seen = true;
                    assert!(entry.tickers.iter().all(|ticker| *ticker == btc.ticker));
                }
                MarketSource::Workspace => {
                    assert!(!entry.tickers.is_empty());
                    if entry.is_comparison {
                        assert_eq!(entry.tickers, vec![eth.ticker, btc.ticker]);
                        comparison_seen += 1;
                    } else {
                        assert!(entry.tickers.iter().all(|ticker| *ticker == eth.ticker));
                    }
                    workspace_seen += 1;
                }
            }
        }
        assert!(independent_seen);
        assert!(workspace_seen >= 5);
        assert_eq!(comparison_seen, 1);

        let (reloaded, restored) = state_round_trip(&workspace);
        assert_eq!(reloaded.layout_manager.layouts.len(), 2);
        assert_eq!(
            reloaded
                .layout_manager
                .layouts
                .iter()
                .map(|layout| layout.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Full Workspace - BTC", "Full Workspace - ETH"]
        );
        assert_eq!(
            reloaded.layout_manager.layouts[0].market_ticker(),
            Some(btc.ticker)
        );
        assert_eq!(
            reloaded.layout_manager.layouts[1].market_ticker(),
            Some(eth.ticker)
        );
        assert_eq!(
            reloaded.layout_manager.layouts[0].template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert_eq!(
            reloaded.layout_manager.layouts[1].template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert!(!reloaded.auto_save_workspaces);
        assert!(!reloaded.restore_last_workspace);

        assert_eq!(restored.layout_manager.layouts.len(), 2);
        assert_eq!(
            restored
                .layout_manager
                .layouts
                .iter()
                .map(|layout| layout.id.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Full Workspace - BTC", "Full Workspace - ETH"]
        );
        assert_eq!(restored.layout_manager.layouts[0].market, Some(btc.ticker));
        assert_eq!(restored.layout_manager.layouts[1].market, Some(eth.ticker));
        assert_eq!(
            restored.layout_manager.layouts[0].template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert_eq!(
            restored.layout_manager.layouts[1].template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert!(
            restored
                .layout_manager
                .get(original_id)
                .is_some_and(|layout| layout.id.name == "Full Workspace - BTC")
        );
        assert!(
            restored
                .layout_manager
                .get(duplicate_id)
                .is_some_and(|layout| layout.id.name == "Full Workspace - ETH")
        );
        assert!(!restored.auto_save_workspaces);
        assert!(!restored.restore_last_workspace);
    }

    #[test]
    fn reset_to_template_is_provenance_gated_and_rebuilds_on_current_market() {
        let handles = test_handles();
        let eth = ticker_info("ETHUSDT");
        let id = Uuid::new_v4();
        let name = "Scalping Flow - ETH".to_string();
        let dashboard = Dashboard::empty(id).with_workspace_market(Some(eth));
        let old_pane_ids = pane_ids(&dashboard);
        let manager = LayoutManager::from_config(
            vec![Layout {
                id: LayoutId {
                    unique: id,
                    name: name.clone(),
                },
                market: Some(eth.ticker),
                template_source: Some(WorkspaceTemplateId::ScalpingOrderFlow),
                dashboard,
            }],
            Some(LayoutId {
                unique: id,
                name: name.clone(),
            }),
        );
        let mut workspace = test_workspace(manager, &handles);
        workspace.auto_save_workspaces = false;
        let window_state = test_window_state();
        let mut notifications = Notifications::new();

        let _ = handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            layout_manager::Message::ResetToTemplate(id),
        );
        let reset = workspace
            .layout_manager
            .get(id)
            .expect("reset workspace must keep its UUID");
        assert_eq!(reset.id.unique, id);
        assert_eq!(reset.id.name, name);
        assert_eq!(
            reset.template_source,
            Some(WorkspaceTemplateId::ScalpingOrderFlow)
        );
        assert_eq!(reset.market, Some(eth.ticker));
        assert_eq!(reset.dashboard.layout_id(), id);
        assert_eq!(reset.dashboard.panes.len(), 5);
        assert_eq!(reset.dashboard.workspace_market(), Some(eth));
        assert!(
            pane_ids(&reset.dashboard)
                .iter()
                .all(|pane_id| !old_pane_ids.contains(pane_id))
        );
        let data_dashboard = data::Dashboard::from(&reset.dashboard);
        let mut markets = Vec::new();
        collect_pane_markets(&data_dashboard.pane, &mut markets);
        assert!(!markets.is_empty());
        assert!(markets.iter().all(|entry| {
            entry.source == MarketSource::Workspace
                && !entry.tickers.is_empty()
                && if entry.is_comparison {
                    entry.tickers.len() == 2
                        && entry.tickers.first().copied() == Some(eth.ticker)
                        && entry.tickers.get(1).copied()
                            == crate::layout::presets::comparison_secondary_ticker(eth.ticker)
                } else {
                    entry.tickers.iter().all(|ticker| *ticker == eth.ticker)
                }
        }));

        let no_source_id = Uuid::new_v4();
        let no_source_dashboard = layout::dashboard_from_data(
            WorkspacePreset::FullWorkspace.build_dashboard(Some(eth)),
            no_source_id,
        );
        let before_ids = pane_ids(&no_source_dashboard);
        let before_data = data::Dashboard::from(&no_source_dashboard);
        let manager = LayoutManager::from_config(
            vec![Layout {
                id: LayoutId {
                    unique: no_source_id,
                    name: "Full Workspace".to_string(),
                },
                market: Some(eth.ticker),
                template_source: None,
                dashboard: no_source_dashboard,
            }],
            Some(LayoutId {
                unique: no_source_id,
                name: "Full Workspace".to_string(),
            }),
        );
        let mut workspace = test_workspace(manager, &handles);
        workspace.auto_save_workspaces = false;
        assert!(
            workspace
                .layout_manager
                .update(layout_manager::Message::ResetToTemplate(no_source_id))
                .is_none()
        );
        let _ = handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            layout_manager::Message::ResetToTemplate(no_source_id),
        );
        let unchanged = workspace
            .layout_manager
            .get(no_source_id)
            .expect("workspace kept");
        assert_eq!(unchanged.id.name, "Full Workspace");
        assert_eq!(unchanged.template_source, None);
        assert_eq!(unchanged.market, Some(eth.ticker));
        assert_eq!(pane_ids(&unchanged.dashboard), before_ids);
        assert_eq!(
            serde_json::to_value(data::Dashboard::from(&unchanged.dashboard)).unwrap(),
            serde_json::to_value(&before_data).unwrap()
        );
    }

    #[test]
    fn drag_reorder_persists_in_state_round_trip() {
        let handles = test_handles();
        let ids = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
        let names = ["First", "Second", "Third"];
        let layouts = ids
            .iter()
            .zip(names)
            .map(|(id, name)| Layout {
                id: LayoutId {
                    unique: *id,
                    name: name.to_string(),
                },
                market: None,
                template_source: None,
                dashboard: Dashboard::empty(*id),
            })
            .collect();
        let manager = LayoutManager::from_config(
            layouts,
            Some(LayoutId {
                unique: ids[0],
                name: names[0].to_string(),
            }),
        );
        let mut workspace = test_workspace(manager, &handles);
        let window_state = test_window_state();
        let mut notifications = Notifications::new();
        let _ = handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            layout_manager::Message::Reorder(column_drag::DragEvent::Dropped {
                index: 0,
                target_index: 3,
            }),
        );
        let order = workspace
            .layout_manager
            .layouts
            .iter()
            .map(|layout| layout.id.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(order, vec!["Second", "Third", "First"]);

        let (reloaded, restored) = state_round_trip(&workspace);
        assert_eq!(
            reloaded
                .layout_manager
                .layouts
                .iter()
                .map(|layout| layout.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Second", "Third", "First"]
        );
        assert_eq!(
            restored
                .layout_manager
                .layouts
                .iter()
                .map(|layout| layout.id.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Second", "Third", "First"]
        );
    }
}
