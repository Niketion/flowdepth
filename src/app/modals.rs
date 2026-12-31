//! Sidebar, settings editors, dialogs, audio and debug-terminal handlers.

use std::borrow::Cow;
use std::sync::Arc;

use crate::{
    Message,
    app::state::{GexServices, SettingsState, WindowState, WorkspaceState},
    connector,
    connector::client::DataSources,
    debug_terminal,
    modal::{
        self,
        audio::AudioStream,
        network_editor::{self, NetworkEditor},
    },
    notify::Notifications,
    screen::{
        self,
        dashboard::{self, pane},
    },
    widget::toast::Toast,
    window,
};
use data::sidebar;
use iced::Task;

pub(crate) fn handle_invalidate_market_data_cache(
    confirm_dialog: &mut Option<screen::ConfirmDialog<Message>>,
    gex_coordinator: &mut connector::gex::GexDataCoordinator,
) -> Task<Message> {
    *confirm_dialog = None;

    let invalidation = gex_coordinator.begin_persistent_invalidation();
    Task::perform(
        async move {
            let gex_result = invalidation
                .write()
                .await
                .map_err(|error| error.to_string());
            let market_result = connector::persistent_cache::clear_market_cache_async().await;
            market_result.and(gex_result)
        },
        Message::InvalidateMarketDataCacheCompleted,
    )
}

pub(crate) fn handle_invalidate_market_data_cache_completed(
    workspace: &mut WorkspaceState,
    window_state: &WindowState,
    notifications: &mut Notifications,
    result: Result<(), String>,
) -> Task<Message> {
    match result {
        Ok(()) => {
            workspace
                .layout_manager
                .iter_dashboards_mut()
                .for_each(|dashboard| {
                    dashboard.invalidate_market_data_cache(&window_state.main_window);
                });
            notifications.push(Toast::info(
                "Market-data cache cleared. Charts are rebuilding from newest to oldest."
                    .to_string(),
            ));
        }
        Err(error) => {
            log::error!("CACHE Clear Error | error={error}");
            notifications.push(Toast::error(format!(
                "Could not clear market-data cache: {error}"
            )));
        }
    }
    Task::none()
}

pub(crate) fn handle_toggle_debug_terminal(
    debug_terminal: &mut debug_terminal::State,
    window_state: &WindowState,
    enabled: bool,
) -> Task<Message> {
    debug_terminal
        .toggle(enabled, window_state.windowing_mode)
        .map(Message::DebugTerminal)
}

pub(crate) fn handle_debug_terminal(
    debug_terminal: &mut debug_terminal::State,
    notifications: &mut Notifications,
    message: debug_terminal::Message,
) -> Task<Message> {
    if matches!(message, debug_terminal::Message::OpenDataFolder) {
        if let Err(err) = data::open_data_folder() {
            notifications.push(Toast::error(format!("Failed to open data folder: {err}")));
        }
        return Task::none();
    }
    debug_terminal.update(message).map(Message::DebugTerminal)
}

pub(crate) fn handle_audio_stream(
    audio_stream: &mut AudioStream,
    notifications: &mut Notifications,
    message: modal::audio::Message,
) -> Task<Message> {
    if let Some(event) = audio_stream.update(message) {
        match event {
            modal::audio::UpdateEvent::RetryFailed(err) => {
                notifications.push(Toast::error(format!("Audio still unavailable: {err}")));
            }
            modal::audio::UpdateEvent::RetrySucceeded => {
                notifications.push(Toast::info(
                    "Audio output re-initialized successfully".to_string(),
                ));
            }
        }
    }
    Task::none()
}

pub(crate) fn handle_data_folder_requested(notifications: &mut Notifications) -> Task<Message> {
    if let Err(err) = data::open_data_folder() {
        notifications.push(Toast::error(format!("Failed to open data folder: {err}")));
    }
    Task::none()
}

pub(crate) fn handle_open_url_requested(
    notifications: &mut Notifications,
    url: Cow<'static, str>,
) -> Task<Message> {
    if let Err(err) = data::open_url(url.as_ref()) {
        notifications.push(Toast::error(format!("Failed to open link: {err}")));
    }
    Task::none()
}

pub(crate) fn handle_network_editor(
    network_editor: &mut NetworkEditor,
    settings: &mut SettingsState,
    confirm_dialog: &mut Option<screen::ConfirmDialog<Message>>,
    window_state: &WindowState,
    workspace: &mut WorkspaceState,
    gex: &mut GexServices,
    msg: network_editor::Message,
) -> Task<Message> {
    let action = network_editor.update(msg, &settings.network_config);

    match action {
        Some(network_editor::Action::ApplyProxy(ref proxy)) => {
            if let Some(proxy) = proxy {
                data::config::auth::save_proxy_auth(proxy);
            } else if let Some(ref old_proxy) = settings.network_config.proxy {
                data::config::auth::delete_proxy_auth(old_proxy);
            }
            settings.network_config.proxy = proxy.clone();

            *confirm_dialog = settings
                .network_config
                .requires_restart_from(&settings.running_network_config)
                .then(|| {
                    screen::ConfirmDialog::new(
                        "Proxy changes saved. Restart now to apply?".to_string(),
                        Box::new(Message::RestartRequested(None)),
                    )
                    .with_confirm_btn_text("Restart now".to_string())
                });

            let main_window = window_state.main_window.id;
            let dashboard = workspace.active_dashboard_mut();

            let mut active_windows = dashboard
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(main_window);

            return window::collect_window_specs(active_windows, Message::SaveStateRequested);
        }
        Some(network_editor::Action::ApplyServerConfig {
            mode,
            url,
            auth_token,
        }) => {
            if let Some(ref url) = url
                && let Some(ref token) = auth_token
            {
                data::config::auth::save_server_token(url, token);
            } else if let Some(ref old_url) = settings.network_config.server_url {
                data::config::auth::delete_server_token(old_url);
            }
            settings.network_config.server_url = url;
            settings.network_config.server_auth_token = auth_token;
            settings.network_config.trade_fetch_mode = mode;

            *confirm_dialog = settings
                .network_config
                .requires_restart_from(&settings.running_network_config)
                .then(|| {
                    screen::ConfirmDialog::new(
                        "Trade fetch mode changed. Restart now to apply?".to_string(),
                        Box::new(Message::RestartRequested(None)),
                    )
                    .with_confirm_btn_text("Restart now".to_string())
                });

            let main_window = window_state.main_window.id;
            let mut active_windows = workspace
                .active_dashboard()
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(main_window);

            return window::collect_window_specs(active_windows, Message::SaveStateRequested);
        }
        Some(network_editor::Action::RequestQuantWheelCode(email)) => {
            let Some(client) = gex.quantwheel_gex_client.clone() else {
                return Task::done(Message::NetworkEditor(network_editor::Message::QuantWheel(
                    network_editor::QuantWheelMsg::CodeRequested(Err(
                        "QuantWheel client is unavailable".to_owned(),
                    )),
                )));
            };
            return Task::perform(
                async move {
                    client
                        .request_login_code(&email)
                        .await
                        .map_err(|error| error.to_string())
                },
                |result| {
                    Message::NetworkEditor(network_editor::Message::QuantWheel(
                        network_editor::QuantWheelMsg::CodeRequested(result),
                    ))
                },
            );
        }
        Some(network_editor::Action::VerifyQuantWheelCode { email, code }) => {
            let Some(client) = gex.quantwheel_gex_client.clone() else {
                return Task::done(Message::NetworkEditor(network_editor::Message::QuantWheel(
                    network_editor::QuantWheelMsg::LoginCompleted(Err(
                        "QuantWheel client is unavailable".to_owned(),
                    )),
                )));
            };
            return Task::perform(
                async move {
                    client
                        .verify_login_code(&email, &code)
                        .await
                        .map_err(|error| error.to_string())
                },
                |result| {
                    Message::NetworkEditor(network_editor::Message::QuantWheel(
                        network_editor::QuantWheelMsg::LoginCompleted(result),
                    ))
                },
            );
        }
        Some(network_editor::Action::QuantWheelSessionChanged(session_cookie)) => {
            if let Some(cookie) = session_cookie.as_deref() {
                data::config::auth::save_quantwheel_session(cookie);
            } else {
                data::config::auth::delete_quantwheel_session();
            }
            settings.network_config.quantwheel_session_cookie = session_cookie.clone();
            gex.quantwheel_gex_client = exchange::options::quantwheel::QuantWheelGexClient::new(
                settings.network_config.proxy.as_ref(),
                session_cookie.as_deref(),
            )
            .map_err(|error| {
                log::error!("QuantWheel GEX client reinitialization failed: {error}");
                error
            })
            .ok();
            gex.gex_coordinator.reconnect();
        }
        Some(network_editor::Action::Exit) => {
            workspace.sidebar.set_menu(Some(sidebar::Menu::Settings));
        }
        None => {}
    }
    Task::none()
}

pub(crate) fn handle_sidebar(
    workspace: &mut WorkspaceState,
    settings_page: &mut screen::settings_page::SettingsPageState,
    network_editor: &mut NetworkEditor,
    network_config: &data::Network,
    data_sources: &Arc<DataSources>,
    window_state: &WindowState,
    notifications: &mut Notifications,
    message: crate::screen::dashboard::sidebar::Message,
) -> Task<Message> {
    let close_settings_page = matches!(
        &message,
        crate::screen::dashboard::sidebar::Message::TickersTable(
            crate::screen::dashboard::tickers_table::Message::ToggleTable
        )
    ) || matches!(
        &message,
        crate::screen::dashboard::sidebar::Message::ToggleSidebarMenu(Some(
            sidebar::Menu::Layout | sidebar::Menu::AddView
        ))
    );
    let (task, action) = workspace.sidebar.update(message);
    if close_settings_page {
        settings_page.update(screen::settings_page::Message::Close);
    }

    match action {
        Some(crate::screen::dashboard::sidebar::Action::ToggleSettingsPage) => {
            if settings_page.open {
                settings_page.update(screen::settings_page::Message::Close);
            } else {
                settings_page.update(screen::settings_page::Message::Open(None));
            }
        }
        Some(crate::screen::dashboard::sidebar::Action::OpenWorkspaceManager) => {
            workspace.layout_manager.reset_switcher_state();
            settings_page.update(screen::settings_page::Message::OpenWorkspaces(
                screen::settings_page::WorkspacesTab::Saved,
            ));
        }
        Some(crate::screen::dashboard::sidebar::Action::MenuChanged(Some(
            sidebar::Menu::Network,
        ))) => {
            *network_editor = NetworkEditor::new(network_config);
            workspace.layout_manager.reset_switcher_state();
        }
        Some(crate::screen::dashboard::sidebar::Action::MenuChanged(Some(
            sidebar::Menu::Layout | sidebar::Menu::AddView,
        ))) => {
            settings_page.update(screen::settings_page::Message::Close);
            workspace.layout_manager.reset_switcher_state();
        }
        Some(crate::screen::dashboard::sidebar::Action::MenuChanged(_)) => {
            workspace.layout_manager.reset_switcher_state();
        }
        Some(crate::screen::dashboard::sidebar::Action::AddViewSelected(kind)) => {
            settings_page.update(screen::settings_page::Message::Close);
            let handles = data_sources.exchange.clone();
            let main_window = window_state.main_window.id;
            let workspace_market = workspace.active_workspace_market(main_window);
            return workspace
                .active_dashboard_mut()
                .add_view(&handles, main_window, kind, workspace_market)
                .map(|event| Message::Dashboard {
                    layout_id: None,
                    event,
                });
        }
        Some(crate::screen::dashboard::sidebar::Action::TickerSelected(ticker_info, content)) => {
            let main_window_id = window_state.main_window.id;
            let handles = data_sources.exchange.clone();

            if let Some(kind) = content {
                let task = workspace.active_dashboard_mut().init_focused_pane(
                    &handles,
                    main_window_id,
                    ticker_info,
                    kind,
                );
                return task.map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                });
            }

            let switch_task =
                workspace.switch_active_workspace_market(&handles, main_window_id, ticker_info);
            let save_task =
                crate::app::layout_window::auto_save_workspace_task(workspace, window_state);
            return switch_task.chain(save_task);
        }
        Some(crate::screen::dashboard::sidebar::Action::ErrorOccurred(err)) => {
            notifications.push(Toast::error(err.to_string()));
        }
        Some(crate::screen::dashboard::sidebar::Action::MetadataUpdated) => {
            let main_window = window_state.main_window.id;
            for dashboard in workspace.layout_manager.iter_dashboards_mut() {
                dashboard.refresh_market_streams_after_metadata_update(main_window);
            }
        }
        None => {}
    }

    task.map(Message::Sidebar)
}

/// Runs a command selected from the command palette through the application's
/// existing handlers and dashboard routing.
pub(crate) fn handle_command_palette(
    workspace: &mut WorkspaceState,
    debug_terminal_enabled: bool,
    data_sources: &Arc<DataSources>,
    window_state: &WindowState,
    action: modal::command_palette::CommandAction,
) -> Task<Message> {
    use modal::command_palette::CommandAction;

    match action {
        CommandAction::AddView(kind) => Task::done(Message::Sidebar(
            dashboard::sidebar::Message::AddViewSelected(kind),
        )),
        CommandAction::SelectLayout(layout_id) => Task::done(Message::Layouts(
            modal::layout_manager::Message::SelectActive(layout_id),
        )),
        CommandAction::CreatePreset(preset) => Task::done(Message::Layouts(
            modal::layout_manager::Message::CreateFromPreset(preset),
        )),
        CommandAction::SwitchMarket(ticker_info) => {
            let main_window = window_state.main_window.id;
            let switch_task = workspace.switch_active_workspace_market(
                &data_sources.exchange,
                main_window,
                ticker_info,
            );
            let save_task =
                crate::app::layout_window::auto_save_workspace_task(workspace, window_state);
            switch_task.chain(save_task)
        }
        CommandAction::OpenMenu(menu) => match menu {
            sidebar::Menu::Settings => Task::done(Message::SettingsPage(
                screen::settings_page::Message::Open(None),
            )),
            menu => Task::done(Message::Sidebar(
                dashboard::sidebar::Message::ToggleSidebarMenu(Some(menu)),
            )),
        },
        CommandAction::OpenAppearance => {
            Task::done(Message::SettingsPage(screen::settings_page::Message::Open(
                Some(screen::settings_page::SettingsCategory::Appearance),
            )))
        }
        CommandAction::ToggleMarkets => {
            Task::done(Message::Sidebar(dashboard::sidebar::Message::TickersTable(
                dashboard::tickers_table::Message::ToggleTable,
            )))
        }
        CommandAction::ToggleDebugTerminal => {
            Task::done(Message::ToggleDebugTerminal(!debug_terminal_enabled))
        }
        CommandAction::ToggleFocusedPaneMaximize => {
            let main_window = window_state.main_window.id;
            let dashboard = workspace.active_dashboard();
            let Some((window, pane_id)) = dashboard.focus else {
                return Task::none();
            };
            if window != main_window {
                return Task::none();
            }
            let message = if dashboard.panes.maximized().is_some() {
                pane::Message::Restore
            } else {
                pane::Message::MaximizePane(pane_id)
            };
            Task::done(Message::Dashboard {
                layout_id: None,
                event: dashboard::Message::Pane(window, message),
            })
        }
        CommandAction::OpenFocusedPaneIndicators => {
            let dashboard = workspace.active_dashboard();
            let Some((window, pane_id)) = dashboard.focus else {
                return Task::none();
            };
            Task::done(Message::Dashboard {
                layout_id: None,
                event: dashboard::Message::Pane(
                    window,
                    pane::Message::PaneEvent(
                        pane_id,
                        pane::Event::ShowModal(modal::pane::Modal::Indicators),
                    ),
                ),
            })
        }
    }
}
