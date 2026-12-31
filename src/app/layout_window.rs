//! Window lifecycle, layout persistence, dashboard message routing and templates.

use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::sync::Arc;

#[cfg(target_os = "windows")]
use crate::app::state::DockingState;
use crate::app::state::{WindowState, WorkspaceState};
use crate::{
    LayoutId, Message, connector, debug_terminal, layout, modal,
    notify::Notifications,
    power_guard,
    screen::{self, dashboard},
    template_file_name,
    widget::toast::Toast,
    window,
};
use data::layout::WindowSpec;
use iced::Task;

pub(crate) struct SaveStateContext<'a> {
    pub(crate) workspace: &'a mut WorkspaceState,
    pub(crate) main_window: window::Id,
    pub(crate) audio_stream: &'a modal::audio::AudioStream,
    pub(crate) settings: &'a modal::settings::Settings,
    pub(crate) network_config: &'a data::Network,
    pub(crate) update: &'a crate::update::UpdateState,
    pub(crate) debug_terminal: &'a debug_terminal::State,
    pub(crate) gex_coordinator: &'a mut connector::gex::GexDataCoordinator,
}

pub(crate) fn serialized_layouts(workspace: &WorkspaceState) -> data::Layouts {
    let mut ser_layouts = vec![];
    for layout in &workspace.layout_manager.layouts {
        if let Some(layout) = workspace.layout_manager.get(layout.id.unique) {
            let serialized_dashboard = data::Dashboard::from(&layout.dashboard);
            ser_layouts.push(data::Layout {
                id: Some(layout.id.unique.to_string()),
                name: layout.id.name.clone(),
                market: layout.market.map(exchange::SerTicker::from_parts),
                template_source: layout.template_source,
                dashboard: serialized_dashboard,
            });
        }
    }

    data::Layouts {
        layouts: ser_layouts,
        active_layout: workspace
            .layout_manager
            .active_layout_id()
            .map(|layout| layout.name.to_string()),
    }
}

impl SaveStateContext<'_> {
    fn save_state_to_disk(&mut self, windows: &HashMap<window::Id, WindowSpec>) {
        self.workspace
            .active_dashboard_mut()
            .popout
            .iter_mut()
            .for_each(|(id, (_, window_spec))| {
                if let Some(new_window_spec) = windows.get(id) {
                    *window_spec = *new_window_spec;
                }
            });

        self.workspace.sidebar.sync_tickers_table_settings();

        let layouts = serialized_layouts(self.workspace);

        let main_window_spec = windows
            .iter()
            .find(|(id, _)| **id == self.main_window)
            .map(|(_, spec)| *spec);

        let audio_cfg = data::AudioStream::from(self.audio_stream);

        let state = data::State::from_parts(
            layouts,
            self.workspace.theme.clone(),
            main_window_spec,
            self.settings.timezone,
            self.workspace.sidebar.state.clone(),
            self.settings.ui_scale_factor,
            audio_cfg,
            self.network_config.for_persistence(),
            self.settings.volume_size_unit,
            self.debug_terminal.enabled(),
            self.workspace.sidebar.cache_enabled(),
        )
        .with_favorite_drawing_tools(self.workspace.favorite_drawing_tools.clone())
        .with_update_preferences(
            self.update.automatic_checks,
            self.update.dismissed_version.clone(),
        )
        .with_workspace_preferences(
            self.workspace.auto_save_workspaces,
            self.workspace.restore_last_workspace,
        );

        match data::save_saved_state_atomic(&state) {
            Ok(()) => {
                log::info!("Persisted state to {}", data::SAVED_STATE_PATH);
            }
            Err(e) => {
                log::error!("SAVED_STATE SaveFailed | error={e}");
            }
        }

        self.workspace.sidebar.persist_metadata_cache();
    }
}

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
        window::Event::Resized(id, size) => {
            if id == window_state.main_window.id {
                window_state.main_window_width = size.width;
            }
        }
        window::Event::Focused(id) => {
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

fn flush_persistent_cache(gex_coordinator: &mut connector::gex::GexDataCoordinator) {
    if let Err(error) = gex_coordinator.flush_and_drain() {
        log::warn!("GEX pending save flush failed: {error}");
    }
}

fn shutdown_persistent_cache_on_exit() {
    use crate::connector::persistent_cache::{
        CACHE_WORKER_SHUTDOWN_TIMEOUT, CacheShutdownOutcome, shutdown_market_cache_worker,
    };

    let outcome = shutdown_market_cache_worker(CACHE_WORKER_SHUTDOWN_TIMEOUT);
    match outcome {
        CacheShutdownOutcome::NotStarted
        | CacheShutdownOutcome::Drained
        | CacheShutdownOutcome::AlreadyShutdown => {}
        CacheShutdownOutcome::TimedOut
        | CacheShutdownOutcome::WorkerFailed
        | CacheShutdownOutcome::WorkerUnavailable => {
            log::warn!("CACHE WorkerShutdownNotDrained | outcome={outcome:?}");
        }
    }
}

fn flush_persistent_cache_on_restart() {
    use crate::connector::persistent_cache::{
        CACHE_WORKER_SHUTDOWN_TIMEOUT, CacheFlushOutcome, flush_market_cache_worker,
    };

    let outcome = flush_market_cache_worker(CACHE_WORKER_SHUTDOWN_TIMEOUT);
    match outcome {
        CacheFlushOutcome::NotStarted | CacheFlushOutcome::Flushed => {}
        CacheFlushOutcome::Closed
        | CacheFlushOutcome::TimedOut
        | CacheFlushOutcome::WorkerFailed
        | CacheFlushOutcome::WorkerUnavailable => {
            log::warn!("CACHE WorkerFlushNotDrained | outcome={outcome:?}");
        }
    }
}

pub(crate) fn handle_exit_requested(
    mut context: SaveStateContext<'_>,
    windows: HashMap<window::Id, WindowSpec>,
) -> Task<Message> {
    if context.workspace.save_state_enabled {
        context.save_state_to_disk(&windows);
    } else {
        log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
    }
    flush_persistent_cache(context.gex_coordinator);
    shutdown_persistent_cache_on_exit();
    power_guard::windows_power::cleanup();
    iced::exit()
}

pub(crate) fn handle_save_state_requested(
    mut context: SaveStateContext<'_>,
    windows: HashMap<window::Id, WindowSpec>,
) -> Task<Message> {
    if context.workspace.save_state_enabled {
        context.save_state_to_disk(&windows);
    } else {
        log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
    }
    Task::none()
}

pub(crate) enum RestartOutcome {
    Handled(Task<Message>),
    Restart,
}

pub(crate) fn handle_restart_requested(
    mut context: SaveStateContext<'_>,
    confirm_dialog: &mut Option<screen::ConfirmDialog<Message>>,
    windows: Option<HashMap<window::Id, WindowSpec>>,
) -> RestartOutcome {
    match windows {
        Some(windows) => {
            if context.workspace.save_state_enabled {
                context.save_state_to_disk(&windows);
            } else {
                log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
            }
            flush_persistent_cache(context.gex_coordinator);
            flush_persistent_cache_on_restart();
            RestartOutcome::Restart
        }
        None => {
            *confirm_dialog = None;

            let mut active_windows = context
                .workspace
                .active_dashboard()
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(context.main_window);

            RestartOutcome::Handled(window::collect_window_specs(active_windows, |windows| {
                Message::RestartRequested(Some(windows))
            }))
        }
    }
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

pub(crate) fn handle_theme_selected(
    workspace: &mut WorkspaceState,
    main_window: window::Id,
    theme: iced_core::Theme,
) -> Task<Message> {
    workspace.theme = data::Theme(theme.clone());

    for dashboard in workspace.layout_manager.iter_dashboards_mut() {
        dashboard.theme_updated(main_window, &theme);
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

fn preset_ticker(
    workspace: &WorkspaceState,
    main_window: window::Id,
) -> Option<exchange::TickerInfo> {
    let dashboard = workspace.active_dashboard();
    let focused = dashboard.focus.and_then(|(window, pane)| {
        if window == main_window {
            dashboard.panes.get(pane)
        } else {
            dashboard
                .popout
                .get(&window)
                .and_then(|(panes, _)| panes.get(pane))
        }
    });

    focused
        .into_iter()
        .chain(dashboard.panes.iter().map(|(_, state)| state))
        .chain(
            dashboard
                .popout
                .values()
                .flat_map(|(panes, _)| panes.iter().map(|(_, state)| state)),
        )
        .find_map(|state| {
            state.stream_pair().or_else(|| {
                waiting_ticker(&state.streams)
                    .and_then(|ticker| workspace.sidebar.ticker_info(&ticker))
            })
        })
}

fn waiting_ticker(streams: &data::stream::ResolvedStream) -> Option<exchange::Ticker> {
    match streams {
        data::stream::ResolvedStream::Waiting { streams, .. }
        | data::stream::ResolvedStream::Blocked { streams, .. } => {
            streams.first().map(data::stream::PersistStreamKind::ticker)
        }
        data::stream::ResolvedStream::PartiallyReady { configured, .. } => configured
            .first()
            .map(data::stream::PersistStreamKind::ticker),
        data::stream::ResolvedStream::Ready(_) => None,
    }
}

fn switch_active_layout(
    window_state: &WindowState,
    workspace: &mut WorkspaceState,
    layout: uuid::Uuid,
) -> Task<Message> {
    let active_popout_keys = workspace
        .active_dashboard()
        .popout
        .keys()
        .copied()
        .collect::<Vec<_>>();

    let window_tasks = Task::batch(
        active_popout_keys
            .iter()
            .map(|&popout_id| window::close::<window::Id>(popout_id))
            .collect::<Vec<_>>(),
    )
    .discard();

    let old_layout_id = workspace
        .layout_manager
        .active_layout_id()
        .as_ref()
        .map(|layout| layout.unique);

    window::collect_window_specs(active_popout_keys, dashboard::Message::SavePopoutSpecs)
        .map(move |msg| Message::Dashboard {
            layout_id: old_layout_id,
            event: msg,
        })
        .chain(window_tasks)
        .chain(workspace.load_layout(window_state, layout, window_state.main_window.id))
}

fn clear_workspace_market_drawings(pane: &mut data::Pane) {
    match pane {
        data::Pane::Split { a, b, .. } => {
            clear_workspace_market_drawings(a);
            clear_workspace_market_drawings(b);
        }
        data::Pane::KlineChart {
            settings,
            drawings,
            drawings_by_ticker,
            ..
        } if settings.market_source == data::layout::pane::MarketSource::Workspace => {
            drawings.clear();
            drawings_by_ticker.clear();
        }
        _ => {}
    }
}

fn pane_has_unsupported_gex(state: &dashboard::pane::State) -> bool {
    matches!(
        &state.content,
        dashboard::pane::Content::Gex {
            unsupported: true,
            ..
        }
    )
}

fn dashboard_has_unsupported_gex(dashboard: &dashboard::Dashboard) -> bool {
    dashboard
        .panes
        .iter()
        .any(|(_, state)| pane_has_unsupported_gex(state))
        || dashboard
            .popout
            .values()
            .flat_map(|(panes, _)| panes.iter())
            .any(|(_, state)| pane_has_unsupported_gex(state))
}

pub(crate) fn handle_market_switcher(
    switcher: &mut modal::market_switcher::MarketSwitcher,
    window_state: &WindowState,
    handles: &exchange::adapter::AdapterHandles,
    workspace: &mut WorkspaceState,
    message: modal::market_switcher::Message,
) -> Task<Message> {
    let action = {
        let tickers = &workspace.sidebar.tickers_table;
        switcher.update(message, tickers)
    };

    match action {
        Some(modal::market_switcher::Action::Select(ticker_info)) => {
            let main_window = window_state.main_window.id;
            let switch_task =
                workspace.switch_active_workspace_market(handles, main_window, ticker_info);
            let save_task = auto_save_workspace_task(workspace, window_state);
            Task::batch([switch_task, save_task])
        }
        Some(modal::market_switcher::Action::ToggleFavorite(ticker)) => {
            workspace
                .sidebar
                .tickers_table
                .update(dashboard::tickers_table::Message::FavoriteTicker(ticker));
            Task::none()
        }
        None => Task::none(),
    }
}

pub(crate) fn auto_save_workspace_task(
    workspace: &WorkspaceState,
    window_state: &WindowState,
) -> Task<Message> {
    if !workspace.auto_save_workspaces {
        return Task::none();
    }
    let mut active_windows = workspace
        .active_dashboard()
        .popout
        .keys()
        .copied()
        .collect::<Vec<window::Id>>();
    active_windows.push(window_state.main_window.id);
    window::collect_window_specs(active_windows, Message::SaveStateRequested)
}

pub(crate) fn handle_layouts(
    window_state: &WindowState,
    handles: &exchange::adapter::AdapterHandles,
    workspace: &mut WorkspaceState,
    notifications: &mut Notifications,
    message: modal::layout_manager::Message,
) -> Task<Message> {
    let deleting_active_popouts = match &message {
        modal::layout_manager::Message::RemoveLayout(id)
            if workspace
                .layout_manager
                .active_layout_id()
                .is_some_and(|active| active.unique == *id) =>
        {
            workspace
                .layout_manager
                .get(*id)
                .map(|layout| layout.dashboard.popout.keys().copied().collect::<Vec<_>>())
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let auto_save_after = matches!(
        &message,
        modal::layout_manager::Message::Reorder(_)
            | modal::layout_manager::Message::RenameSubmit
            | modal::layout_manager::Message::CloneLayout(_)
    );
    let action = workspace.layout_manager.update(message);

    match action {
        Some(modal::layout_manager::Action::Select(layout)) => {
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            return switch_active_layout(window_state, workspace, layout)
                .chain(auto_save_workspace_task(workspace, window_state));
        }
        Some(modal::layout_manager::Action::CreateFromPreset(preset)) => {
            let ticker = preset_ticker(workspace, window_state.main_window.id)
                .unwrap_or_else(layout::presets::default_ticker);
            let id = uuid::Uuid::new_v4();
            let name = workspace
                .layout_manager
                .ensure_unique_name(preset.short_name(), id);
            let dashboard = preset.build_dashboard(Some(ticker));
            workspace.layout_manager.insert_layout_with_context(
                LayoutId {
                    unique: id,
                    name: name.clone(),
                },
                layout::dashboard_from_data(dashboard, id),
                Some(ticker.ticker),
                Some(preset.template_id()),
            );
            notifications.push(Toast::info(format!("Created workspace preset {name}")));
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            return switch_active_layout(window_state, workspace, id)
                .chain(auto_save_workspace_task(workspace, window_state));
        }
        Some(modal::layout_manager::Action::CreateFromTemplate {
            template,
            name,
            market,
        }) => {
            let id = uuid::Uuid::new_v4();
            let resolved_name = workspace.layout_manager.ensure_unique_name(&name, id);
            let (dashboard, source_name) = if let Some(preset) =
                layout::presets::WorkspacePreset::from_template_id(template)
            {
                (
                    layout::dashboard_from_data(preset.build_dashboard(market), id),
                    preset.short_name(),
                )
            } else {
                (
                    dashboard::Dashboard::empty(id).with_workspace_market(market),
                    "Blank Workspace",
                )
            };
            let unsupported_gex = dashboard_has_unsupported_gex(&dashboard);
            workspace.layout_manager.insert_layout_with_context(
                LayoutId {
                    unique: id,
                    name: resolved_name.clone(),
                },
                dashboard,
                market.map(|info| info.ticker),
                Some(template),
            );
            notifications.push(Toast::info(if unsupported_gex {
                format!(
                    "Created {resolved_name} from \"{source_name}\". GEX is unsupported for this market."
                )
            } else {
                format!("Created {resolved_name} from \"{source_name}\"")
            }));
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            let select_task = switch_active_layout(window_state, workspace, id);
            let save_task = auto_save_workspace_task(workspace, window_state);
            return select_task.chain(save_task);
        }
        Some(modal::layout_manager::Action::Clone(id)) => {
            let manager = &mut workspace.layout_manager;

            let source_data = manager.get(id).map(|layout| {
                (
                    layout.id.name.clone(),
                    layout.market,
                    layout.template_source,
                    data::Dashboard::from(&layout.dashboard),
                )
            });

            if let Some((name, market, template_source, ser_dashboard)) = source_data {
                let new_uid = uuid::Uuid::new_v4();
                let new_layout = LayoutId {
                    unique: new_uid,
                    name: manager.ensure_unique_name(&name, new_uid),
                };
                let dashboard = layout::dashboard_from_data(ser_dashboard, new_uid);
                manager.insert_layout_with_context(new_layout, dashboard, market, template_source);
                notifications.push(Toast::info(
                    "Current dashboard saved as a new template".to_string(),
                ));
            }
        }
        Some(modal::layout_manager::Action::CloneForMarket { source, ticker }) => {
            let Some((source_name, template_source, mut copied)) =
                workspace.layout_manager.get(source).map(|layout| {
                    (
                        layout.id.name.clone(),
                        layout.template_source,
                        data::Dashboard::from(&layout.dashboard),
                    )
                })
            else {
                return Task::none();
            };
            clear_workspace_market_drawings(&mut copied.pane);
            for (pane, _) in &mut copied.popout {
                clear_workspace_market_drawings(pane);
            }
            let id = uuid::Uuid::new_v4();
            let name = workspace
                .layout_manager
                .suggested_clone_name(source, ticker.ticker, id);
            let mut dashboard = layout::dashboard_from_data(copied, id);
            let market_task = dashboard
                .switch_workspace_market(handles, window_state.main_window.id, ticker)
                .map(move |event| Message::Dashboard {
                    layout_id: Some(id),
                    event,
                });
            let unsupported_gex = dashboard_has_unsupported_gex(&dashboard);
            workspace.layout_manager.insert_layout_with_context(
                LayoutId {
                    unique: id,
                    name: name.clone(),
                },
                dashboard,
                Some(ticker.ticker),
                template_source,
            );
            notifications.push(Toast::info(if unsupported_gex {
                format!(
                    "Created {name} from \"{source_name}\". GEX is unsupported for this market."
                )
            } else {
                format!("Created {name} from \"{source_name}\"")
            }));
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            let select_task = switch_active_layout(window_state, workspace, id);
            let save_task = auto_save_workspace_task(workspace, window_state);
            return Task::batch([select_task.chain(save_task), market_task]);
        }
        Some(modal::layout_manager::Action::Export(id)) => {
            let result = workspace
                .layout_manager
                .get(id)
                .ok_or_else(|| "Template not found".to_string())
                .and_then(layout::export_template);
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error) => {
                    notifications.push(Toast::error(error));
                    return Task::none();
                }
            };
            let suggested_name = workspace
                .layout_manager
                .get(id)
                .map(|layout| template_file_name(&layout.id.name))
                .unwrap_or_else(|| "dashboard-template.json".to_string());
            return Task::perform(
                async move {
                    let Some(file) = rfd::AsyncFileDialog::new()
                        .add_filter("Flowdepth template", &["json"])
                        .set_file_name(suggested_name)
                        .save_file()
                        .await
                    else {
                        return Ok(None);
                    };
                    file.write(&bytes)
                        .await
                        .map_err(|error| error.to_string())?;
                    Ok(Some(file.path().display().to_string()))
                },
                Message::TemplateExported,
            );
        }
        Some(modal::layout_manager::Action::Import) => {
            return Task::perform(
                async {
                    let Some(file) = rfd::AsyncFileDialog::new()
                        .add_filter("Flowdepth template", &["json"])
                        .pick_file()
                        .await
                    else {
                        return Ok(None);
                    };
                    Ok(Some(file.read().await))
                },
                Message::TemplateImported,
            );
        }
        Some(modal::layout_manager::Action::Deleted {
            removed,
            next_active,
        }) => {
            log::debug!("WorkspaceDeleted id={removed}");
            let close_task = Task::batch(
                deleting_active_popouts
                    .into_iter()
                    .map(window::close::<window::Id>)
                    .collect::<Vec<_>>(),
            )
            .discard();
            if let Some(next) = next_active {
                workspace.sidebar.set_menu(None);
                workspace.layout_manager.reset_switcher_state();
                return close_task
                    .chain(workspace.load_layout(window_state, next, window_state.main_window.id))
                    .chain(auto_save_workspace_task(workspace, window_state));
            }
            return close_task.chain(auto_save_workspace_task(workspace, window_state));
        }
        Some(modal::layout_manager::Action::ResetToTemplate(id)) => {
            let Some((name, template_source, market, workspace_market, old_popouts)) =
                workspace.layout_manager.get(id).map(|layout| {
                    (
                        layout.id.name.clone(),
                        layout.template_source,
                        layout.market,
                        layout.dashboard.workspace_market(),
                        layout.dashboard.popout.keys().copied().collect::<Vec<_>>(),
                    )
                })
            else {
                return Task::none();
            };
            let Some(template) = template_source else {
                return Task::none();
            };
            let market_info = market
                .and_then(|ticker| workspace.sidebar.ticker_info(&ticker))
                .or(workspace_market)
                .or_else(|| {
                    market.map(|ticker| exchange::TickerInfo::new(ticker, 0.01, 0.001, None))
                });
            let (fresh_dashboard, source_name) = if let Some(preset) =
                layout::presets::WorkspacePreset::from_template_id(template)
            {
                (
                    layout::dashboard_from_data(preset.build_dashboard(market_info), id)
                        .with_workspace_market(market_info),
                    preset.short_name(),
                )
            } else {
                (
                    dashboard::Dashboard::empty(id).with_workspace_market(market_info),
                    "Blank Workspace",
                )
            };
            let was_active = workspace
                .layout_manager
                .active_layout_id()
                .is_some_and(|active| active.unique == id);
            if let Some(layout) = workspace.layout_manager.get_mut(id) {
                layout.dashboard = fresh_dashboard;
            }
            notifications.push(Toast::info(format!("Reset {name} to \"{source_name}\"")));
            let reset_task = if was_active {
                let close_popouts = Task::batch(
                    old_popouts
                        .into_iter()
                        .map(window::close::<window::Id>)
                        .collect::<Vec<_>>(),
                )
                .discard();
                close_popouts.chain(workspace.load_layout(
                    window_state,
                    id,
                    window_state.main_window.id,
                ))
            } else {
                Task::none()
            };
            return reset_task.chain(auto_save_workspace_task(workspace, window_state));
        }
        Some(modal::layout_manager::Action::ToggleFavorite(ticker)) => {
            workspace
                .sidebar
                .tickers_table
                .update(dashboard::tickers_table::Message::FavoriteTicker(ticker));
            return Task::none();
        }
        Some(modal::layout_manager::Action::Dismiss) => {
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
        }
        Some(modal::layout_manager::Action::BrowseTemplates) => {
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            return Task::done(Message::SettingsPage(
                screen::settings_page::Message::OpenWorkspaces(
                    screen::settings_page::WorkspacesTab::Templates,
                ),
            ));
        }
        Some(modal::layout_manager::Action::ManageWorkspaces) => {
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            return Task::done(Message::SettingsPage(
                screen::settings_page::Message::OpenWorkspaces(
                    screen::settings_page::WorkspacesTab::Saved,
                ),
            ));
        }
        None => {}
    }
    if auto_save_after {
        return auto_save_workspace_task(workspace, window_state);
    }
    Task::none()
}

pub(crate) fn handle_template_imported(
    workspace: &mut WorkspaceState,
    notifications: &mut Notifications,
    result: Result<Option<Vec<u8>>, String>,
) -> Task<Message> {
    match result {
        Ok(Some(bytes)) => match layout::import_template(&bytes) {
            Ok(imported) => {
                let id = uuid::Uuid::new_v4();
                let name = workspace
                    .layout_manager
                    .ensure_unique_name(&imported.name, id);
                let dashboard = layout::dashboard_from_data(imported.dashboard, id);
                let market = imported.market.as_ref().map(|ticker| ticker.ticker);
                workspace.layout_manager.insert_layout_with_context(
                    LayoutId {
                        unique: id,
                        name: name.clone(),
                    },
                    dashboard,
                    market,
                    imported.template_source,
                );
                notifications.push(Toast::info(format!("Imported template {name}")));
            }
            Err(error) => notifications.push(Toast::error(error)),
        },
        Ok(None) => {}
        Err(error) => {
            notifications.push(Toast::error(format!("Could not import template: {error}")))
        }
    }
    Task::none()
}

pub(crate) fn handle_template_exported(
    notifications: &mut Notifications,
    result: Result<Option<String>, String>,
) -> Task<Message> {
    match result {
        Ok(Some(path)) => notifications.push(Toast::info(format!("Template exported to {path}"))),
        Ok(None) => {}
        Err(error) => {
            notifications.push(Toast::error(format!("Could not export template: {error}")))
        }
    }
    Task::none()
}

pub(crate) fn handle_apply_volume_size_unit(
    workspace: &WorkspaceState,
    main_window: window::Id,
    settings: &mut modal::settings::Settings,
    confirm_dialog: &mut Option<screen::ConfirmDialog<Message>>,
    pref: exchange::SizeUnit,
) -> Task<Message> {
    settings.volume_size_unit = pref;
    *confirm_dialog = None;

    let mut active_windows: Vec<window::Id> = workspace
        .active_dashboard()
        .popout
        .keys()
        .copied()
        .collect();
    active_windows.push(main_window);

    window::collect_window_specs(active_windows, |windows| {
        Message::RestartRequested(Some(windows))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{WindowState, WorkspaceState};
    use crate::layout::presets::WorkspacePreset;
    use crate::layout::{Layout, LayoutId};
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

    fn collect_pane_markets(
        pane: &data::Pane,
        out: &mut Vec<(MarketSource, Vec<exchange::Ticker>)>,
    ) {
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
            | data::Pane::ComparisonChart {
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
            } => out.push((
                settings.market_source,
                stream_type.iter().map(stream_ticker).collect(),
            )),
            data::Pane::GexChart {
                liquidity_reference,
                settings,
                ..
            } => out.push((
                settings.market_source,
                liquidity_reference.iter().map(|info| info.ticker).collect(),
            )),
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
        assert!(
            original_markets
                .iter()
                .all(|(_, tickers)| tickers.iter().all(|ticker| *ticker == btc.ticker))
        );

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
        for (source, tickers) in &duplicate_markets {
            match source {
                MarketSource::Independent => {
                    independent_seen = true;
                    assert!(tickers.iter().all(|ticker| *ticker == btc.ticker));
                }
                MarketSource::Workspace => {
                    assert!(!tickers.is_empty());
                    assert!(tickers.iter().all(|ticker| *ticker == eth.ticker));
                    workspace_seen += 1;
                }
            }
        }
        assert!(independent_seen);
        assert!(workspace_seen >= 5);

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
        assert!(markets.iter().all(|(source, tickers)| {
            *source == MarketSource::Workspace
                && !tickers.is_empty()
                && tickers.iter().all(|ticker| *ticker == eth.ticker)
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
