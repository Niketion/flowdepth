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

        let mut ser_layouts = vec![];
        for layout in &self.workspace.layout_manager.layouts {
            if let Some(layout) = self.workspace.layout_manager.get(layout.id.unique) {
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

        let layouts = data::Layouts {
            layouts: ser_layouts,
            active_layout: self
                .workspace
                .layout_manager
                .active_layout_id()
                .map(|layout| layout.name.to_string())
                .clone(),
        };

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

fn auto_save_workspace_task(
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
        | modal::layout_manager::Message::ConfirmDelete(id)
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
    let action = workspace.layout_manager.update(message);

    match action {
        Some(modal::layout_manager::Action::Select(layout)) => {
            workspace.sidebar.set_menu(None);
            workspace.layout_manager.reset_switcher_state();
            return switch_active_layout(window_state, workspace, layout);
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
            return switch_active_layout(window_state, workspace, id);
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
                return close_task.chain(workspace.load_layout(
                    window_state,
                    next,
                    window_state.main_window.id,
                ));
            }
            return close_task;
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
