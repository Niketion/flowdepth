//! Window lifecycle, layout persistence, dashboard message routing and templates.

use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::sync::Arc;

use crate::{
    Flowsurface, LayoutId, Message, layout, modal, power_guard, screen::dashboard,
    template_file_name, widget::toast::Toast, window,
};
use data::layout::WindowSpec;
use iced::Task;

pub(crate) fn handle_window_event(app: &mut Flowsurface, event: window::Event) -> Task<Message> {
    match event {
        #[cfg(target_os = "windows")]
        window::Event::Opened(id) => {
            if app.windowing_mode.allows_native_popout()
                && !app.closing_main_window
                && let Some((popup, _)) = app.active_dashboard().popout.get(&id)
            {
                return window::docking::watch(id, popup.len() == 1, Message::DockPopout);
            }
        }
        window::Event::CloseRequested(window) => {
            if app.debug_terminal.on_window_closed(window) {
                return window::close(window);
            }

            let main_window = app.main_window.id;
            #[cfg(target_os = "windows")]
            if window == main_window {
                app.closing_main_window = true;
                window::docking::forget_main();
            }
            let startup_active = app.startup_loading.is_active();
            if startup_active {
                let windows = match app.startup_main_window_target.position {
                    window::Position::Specific(position) => HashMap::from([(
                        main_window,
                        WindowSpec::from((&position, &app.startup_main_window_target.size)),
                    )]),
                    window::Position::Centered
                    | window::Position::Default
                    | window::Position::SpecificWith(_) => HashMap::new(),
                };
                return Task::done(Message::ExitRequested(windows));
            }
            #[cfg(target_os = "windows")]
            if window != main_window
                && let Some(pane) = app.active_dashboard().docking_pane_id(window)
            {
                app.retry_docks.retain(|(id, _), _| *id != pane);
            }
            let dashboard = app.active_dashboard_mut();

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
        window::Event::Focused(id) => {
            if crate::DEBUG_WINDOW_DIAGNOSTICS {
                log::debug!(
                    "[window] Focused: id={:?} ({})",
                    id,
                    app.debug_window_label(id)
                );
            }
        }
        window::Event::Unfocused(id) => {
            if crate::DEBUG_WINDOW_DIAGNOSTICS {
                log::debug!(
                    "[window] Unfocused: id={:?} ({})",
                    id,
                    app.debug_window_label(id)
                );
            }
        }
    }
    Task::none()
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_dock_popout(
    app: &mut Flowsurface,
    drop: window::docking::ConfirmedDrop,
) -> Task<Message> {
    use window::docking::Destination;

    if app.closing_main_window
        || !app.windowing_mode.allows_native_popout()
        || app.pending_docks.contains_key(&drop.popup)
    {
        return Task::none();
    }
    match drop.destination {
        Destination::Local(main) if main == app.main_window.id => app
            .active_dashboard_mut()
            .dock_popout(main, drop.popup, drop.zone)
            .map(|event| Message::Dashboard {
                layout_id: None,
                event,
            }),
        Destination::Local(_) => Task::none(),
        Destination::Peer(remote) => {
            use window::docking::peer::{Offer, send};

            let Some(layout) = app.layout_manager.active_layout_id().map(|id| id.unique) else {
                return Task::none();
            };
            let Some((pane_id, pane)) = app.active_dashboard().export_docking_pane(drop.popup)
            else {
                return Task::none();
            };
            if app
                .pending_docks
                .values()
                .any(|pending| pending.pane == pane_id)
            {
                return Task::none();
            }
            let offer = app
                .retry_docks
                .remove(&(pane_id, remote))
                .unwrap_or_else(|| Arc::new(Offer::new(remote, drop.zone, pane)));
            app.pending_docks.insert(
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
    app: &mut Flowsurface,
    incoming: window::docking::peer::Incoming,
) -> Task<Message> {
    use window::docking::peer::Receipt;

    let Some(reply) = incoming.take_reply() else {
        return Task::none();
    };
    let offer = Arc::unwrap_or_clone(incoming.offer);
    let active_layout = app.layout_manager.active_layout_id().map(|id| id.unique);
    let can_import = app.dock_receiver_active();
    let main = app.main_window.id;
    let receipt = app.dock_receipts.import(offer.id, || {
        let layout = active_layout
            .filter(|id| can_import && window::docking::peer::stamp(*id) == offer.layout)?;
        let dashboard = app.layout_manager.mut_dashboard(layout)?;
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
    app: &mut Flowsurface,
    window: window::Id,
    result: Result<bool, String>,
) -> Task<Message> {
    let Some(crate::PendingDock {
        layout,
        pane,
        remote,
        offer,
    }) = app.pending_docks.remove(&window)
    else {
        return Task::none();
    };
    if matches!(result, Ok(true)) {
        let main = app.main_window.id;
        if let Some(dashboard) = app.layout_manager.mut_dashboard(layout) {
            log::info!("WINDOW DockPeerAccepted | side=source");
            if let Some(task) = dashboard.close_exported_pane(main, pane, &offer.pane) {
                app.retry_docks.retain(|(id, _), _| *id != pane);
                return task.map(move |event| Message::Dashboard {
                    layout_id: Some(layout),
                    event,
                });
            }
            app.notifications.push(Toast::warn(
                "The pane was merged. The popout is still open because its configuration changed during the transfer.",
            ));
        }
    } else {
        if !app
            .layout_manager
            .mut_dashboard(layout)
            .is_some_and(|dashboard| dashboard.has_docking_pane(pane))
        {
            return Task::none();
        }
        if let Err(error) = result {
            app.retry_docks.insert((pane, remote), offer);
            log::warn!("WINDOW DockPeerUnconfirmed | error={error}");
            app.notifications.push(Toast::warn(
                "Could not confirm the merge. The popout is still open. You can retry on the same window.",
            ));
        } else {
            app.notifications.push(Toast::warn(
                "The other window could not merge this pane. The popout is still open.",
            ));
        }
    }
    Task::none()
}

fn flush_persistent_cache(app: &mut Flowsurface) {
    if let Err(error) = app.gex_coordinator.flush_and_drain() {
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
    app: &mut Flowsurface,
    windows: HashMap<window::Id, WindowSpec>,
) -> Task<Message> {
    if app.save_state_enabled {
        app.save_state_to_disk(&windows);
    } else {
        log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
    }
    flush_persistent_cache(app);
    shutdown_persistent_cache_on_exit();
    power_guard::windows_power::cleanup();
    iced::exit()
}

pub(crate) fn handle_save_state_requested(
    app: &mut Flowsurface,
    windows: HashMap<window::Id, WindowSpec>,
) -> Task<Message> {
    if app.save_state_enabled {
        app.save_state_to_disk(&windows);
    } else {
        log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
    }
    Task::none()
}

pub(crate) fn handle_restart_requested(
    app: &mut Flowsurface,
    windows: Option<HashMap<window::Id, WindowSpec>>,
) -> Task<Message> {
    match windows {
        Some(windows) => {
            if app.save_state_enabled {
                app.save_state_to_disk(&windows);
            } else {
                log::warn!("SAVED_STATE SaveSkipped | reason=awaiting_corrupt_state_confirmation");
            }
            flush_persistent_cache(app);
            flush_persistent_cache_on_restart();
            app.restart()
        }
        None => {
            app.confirm_dialog = None;

            let mut active_windows = app
                .active_dashboard()
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(app.main_window.id);

            window::collect_window_specs(active_windows, |windows| {
                Message::RestartRequested(Some(windows))
            })
        }
    }
}

pub(crate) fn handle_go_back(app: &mut Flowsurface) -> Task<Message> {
    let main_window = app.main_window.id;

    if app.confirm_dialog.is_some() {
        app.confirm_dialog = None;
    } else if app.sidebar.active_menu().is_some() {
        app.sidebar.set_menu(None);
    } else {
        let dashboard = app.active_dashboard_mut();

        if dashboard.go_back(main_window) {
            return Task::none();
        } else if dashboard.focus.is_some() {
            dashboard.focus = None;
        } else {
            app.sidebar.hide_tickers_table();
        }
    }
    Task::none()
}

pub(crate) fn handle_theme_selected(
    app: &mut Flowsurface,
    theme: iced_core::Theme,
) -> Task<Message> {
    app.theme = data::Theme(theme.clone());

    let main_window = app.main_window.id;
    app.active_dashboard_mut()
        .theme_updated(main_window, &theme);
    Task::none()
}

pub(crate) fn handle_dashboard_message(
    app: &mut Flowsurface,
    id: Option<uuid::Uuid>,
    msg: dashboard::Message,
) -> Task<Message> {
    #[cfg(target_os = "windows")]
    if let dashboard::Message::Pane(window, dashboard::pane::Message::Merge(_)) = &msg
        && app.pending_docks.contains_key(window)
    {
        return Task::none();
    }
    let Some(active_layout) = app.layout_manager.active_layout_id() else {
        log::error!("No active layout to handle dashboard message");
        return Task::none();
    };

    let main_window = app.main_window;
    let layout_id = id.unwrap_or(active_layout.unique);
    if let Some(dashboard) = app.layout_manager.mut_dashboard(layout_id) {
        let (main_task, event) = dashboard.update(
            msg,
            &main_window,
            &layout_id,
            &app.data_sources,
            app.windowing_mode,
        );

        let additional_task = match event {
            Some(dashboard::Event::Notification(toast)) => {
                app.notifications.push(toast);
                Task::none()
            }
            Some(dashboard::Event::ResolveStreams { pane_id, streams }) => {
                let tickers_info = app.sidebar.tickers_info();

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
                        if app.sidebar.is_metadata_loading() {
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
                let theme = app.theme.0.clone();

                let main_window = app.main_window.id;
                app.active_dashboard_mut()
                    .theme_updated(main_window, &theme);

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

pub(crate) fn handle_layouts(
    app: &mut Flowsurface,
    message: modal::layout_manager::Message,
) -> Task<Message> {
    let action = app.layout_manager.update(message);

    match action {
        Some(modal::layout_manager::Action::Select(layout)) => {
            let active_popout_keys = app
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

            let old_layout_id = app
                .layout_manager
                .active_layout_id()
                .as_ref()
                .map(|layout| layout.unique);

            return window::collect_window_specs(
                active_popout_keys,
                dashboard::Message::SavePopoutSpecs,
            )
            .map(move |msg| Message::Dashboard {
                layout_id: old_layout_id,
                event: msg,
            })
            .chain(window_tasks)
            .chain(app.load_layout(layout, app.main_window.id));
        }
        Some(modal::layout_manager::Action::Clone(id)) => {
            let manager = &mut app.layout_manager;

            let source_data = manager.get(id).map(|layout| {
                (
                    layout.id.name.clone(),
                    data::Dashboard::from(&layout.dashboard),
                )
            });

            if let Some((name, ser_dashboard)) = source_data {
                let new_uid = uuid::Uuid::new_v4();
                let new_layout = LayoutId {
                    unique: new_uid,
                    name: manager.ensure_unique_name(&name, new_uid),
                };
                let dashboard = layout::dashboard_from_data(ser_dashboard, new_uid);
                manager.insert_layout(new_layout, dashboard);
                app.notifications.push(Toast::info(
                    "Current dashboard saved as a new template".to_string(),
                ));
            }
        }
        Some(modal::layout_manager::Action::CloneForMarket { source, ticker }) => {
            let Some(mut copied) = app
                .layout_manager
                .get(source)
                .map(|layout| data::Dashboard::from(&layout.dashboard))
            else {
                return Task::none();
            };
            let btc_reference = app
                .sidebar
                .tickers_info()
                .values()
                .filter_map(|info| *info)
                .filter(|info| {
                    exchange::options::resolve_options_underlying(info.ticker)
                        == Some(exchange::options::OptionsUnderlying::Btc)
                })
                .min_by_key(|info| {
                    let (symbol, _) = info.ticker.display_symbol_and_type();
                    (
                        info.exchange() != ticker.exchange(),
                        symbol != "BTCUSDT",
                        symbol,
                    )
                });
            let used_gex_fallback = layout::retarget_dashboard(&mut copied, ticker, btc_reference);
            let id = uuid::Uuid::new_v4();
            let (symbol, _) = ticker.ticker.display_symbol_and_type();
            let name = app.layout_manager.ensure_unique_name(&symbol, id);
            let dashboard = layout::dashboard_from_data(copied, id);
            app.layout_manager.insert_layout(
                LayoutId {
                    unique: id,
                    name: name.clone(),
                },
                dashboard,
            );
            app.notifications.push(Toast::info(if used_gex_fallback {
                format!("Created {name} from the current dashboard. GEX defaults to BTC.")
            } else {
                format!("Created {name} from the current dashboard")
            }));
            return Task::done(Message::Layouts(
                modal::layout_manager::Message::SelectActive(id),
            ));
        }
        Some(modal::layout_manager::Action::Overwrite { source, target }) => {
            let dashboard = app
                .layout_manager
                .get(source)
                .map(|layout| data::Dashboard::from(&layout.dashboard));
            if let Some(dashboard) = dashboard
                && let Some(target_layout) = app.layout_manager.get_mut(target)
            {
                target_layout.dashboard = layout::dashboard_from_data(dashboard, target);
                app.notifications.push(Toast::info(format!(
                    "Saved current dashboard to {}",
                    target_layout.id.name
                )));
            }
        }
        Some(modal::layout_manager::Action::Export(id)) => {
            let result = app
                .layout_manager
                .get(id)
                .ok_or_else(|| "Template not found".to_string())
                .and_then(layout::export_template);
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error) => {
                    app.notifications.push(Toast::error(error));
                    return Task::none();
                }
            };
            let suggested_name = app
                .layout_manager
                .get(id)
                .map(|layout| template_file_name(&layout.id.name))
                .unwrap_or_else(|| "dashboard-template.json".to_string());
            return Task::perform(
                async move {
                    let Some(file) = rfd::AsyncFileDialog::new()
                        .add_filter("FlowSurface template", &["json"])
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
                        .add_filter("FlowSurface template", &["json"])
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
        None => {}
    }
    Task::none()
}

pub(crate) fn handle_template_imported(
    app: &mut Flowsurface,
    result: Result<Option<Vec<u8>>, String>,
) -> Task<Message> {
    match result {
        Ok(Some(bytes)) => match layout::import_template(&bytes) {
            Ok(imported) => {
                let id = uuid::Uuid::new_v4();
                let name = app.layout_manager.ensure_unique_name(&imported.name, id);
                let dashboard = layout::dashboard_from_data(imported.dashboard, id);
                app.layout_manager.insert_layout(
                    LayoutId {
                        unique: id,
                        name: name.clone(),
                    },
                    dashboard,
                );
                app.notifications
                    .push(Toast::info(format!("Imported template {name}")));
            }
            Err(error) => app.notifications.push(Toast::error(error)),
        },
        Ok(None) => {}
        Err(error) => app
            .notifications
            .push(Toast::error(format!("Could not import template: {error}"))),
    }
    Task::none()
}

pub(crate) fn handle_template_exported(
    app: &mut Flowsurface,
    result: Result<Option<String>, String>,
) -> Task<Message> {
    match result {
        Ok(Some(path)) => app
            .notifications
            .push(Toast::info(format!("Template exported to {path}"))),
        Ok(None) => {}
        Err(error) => app
            .notifications
            .push(Toast::error(format!("Could not export template: {error}"))),
    }
    Task::none()
}

pub(crate) fn handle_apply_volume_size_unit(
    app: &mut Flowsurface,
    pref: exchange::SizeUnit,
) -> Task<Message> {
    app.settings.volume_size_unit = pref;
    app.confirm_dialog = None;

    let mut active_windows: Vec<window::Id> =
        app.active_dashboard().popout.keys().copied().collect();
    active_windows.push(app.main_window.id);

    window::collect_window_specs(active_windows, |windows| {
        Message::RestartRequested(Some(windows))
    })
}
