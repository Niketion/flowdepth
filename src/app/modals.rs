//! Sidebar, settings editors, dialogs, audio and debug-terminal handlers.

use std::borrow::Cow;

use crate::{
    Flowsurface, Message, connector, debug_terminal,
    modal::{
        self,
        network_editor::{self, NetworkEditor},
    },
    screen,
    widget::toast::Toast,
    window,
};
use data::sidebar;
use iced::Task;

pub(crate) fn handle_invalidate_market_data_cache(app: &mut Flowsurface) -> Task<Message> {
    app.confirm_dialog = None;

    let invalidation = app.gex_coordinator.begin_persistent_invalidation();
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
    app: &mut Flowsurface,
    result: Result<(), String>,
) -> Task<Message> {
    match result {
        Ok(()) => {
            app.workspace
                .layout_manager
                .iter_dashboards_mut()
                .for_each(|dashboard| {
                    dashboard.invalidate_market_data_cache(&app.window.main_window);
                });
            app.notifications.push(Toast::info(
                "Market-data cache cleared. Charts are rebuilding from newest to oldest."
                    .to_string(),
            ));
        }
        Err(error) => {
            log::error!("CACHE Clear Error | error={error}");
            app.notifications.push(Toast::error(format!(
                "Could not clear market-data cache: {error}"
            )));
        }
    }
    Task::none()
}

pub(crate) fn handle_toggle_debug_terminal(app: &mut Flowsurface, enabled: bool) -> Task<Message> {
    app.debug_terminal
        .toggle(enabled, app.window.windowing_mode)
        .map(Message::DebugTerminal)
}

pub(crate) fn handle_debug_terminal(
    app: &mut Flowsurface,
    message: debug_terminal::Message,
) -> Task<Message> {
    if matches!(message, debug_terminal::Message::OpenDataFolder) {
        if let Err(err) = data::open_data_folder() {
            app.notifications
                .push(Toast::error(format!("Failed to open data folder: {err}")));
        }
        return Task::none();
    }
    app.debug_terminal
        .update(message)
        .map(Message::DebugTerminal)
}

pub(crate) fn handle_audio_stream(
    app: &mut Flowsurface,
    message: modal::audio::Message,
) -> Task<Message> {
    if let Some(event) = app.audio_stream.update(message) {
        match event {
            modal::audio::UpdateEvent::RetryFailed(err) => {
                app.notifications
                    .push(Toast::error(format!("Audio still unavailable: {err}")));
            }
            modal::audio::UpdateEvent::RetrySucceeded => {
                app.notifications.push(Toast::info(
                    "Audio output re-initialized successfully".to_string(),
                ));
            }
        }
    }
    Task::none()
}

pub(crate) fn handle_data_folder_requested(app: &mut Flowsurface) -> Task<Message> {
    if let Err(err) = data::open_data_folder() {
        app.notifications
            .push(Toast::error(format!("Failed to open data folder: {err}")));
    }
    Task::none()
}

pub(crate) fn handle_open_url_requested(
    app: &mut Flowsurface,
    url: Cow<'static, str>,
) -> Task<Message> {
    if let Err(err) = data::open_url(url.as_ref()) {
        app.notifications
            .push(Toast::error(format!("Failed to open link: {err}")));
    }
    Task::none()
}

pub(crate) fn handle_theme_editor(
    app: &mut Flowsurface,
    msg: modal::theme_editor::Message,
) -> Task<Message> {
    let action = app
        .theme_editor
        .update(msg, &app.workspace.theme.clone().into());

    match action {
        Some(modal::theme_editor::Action::Exit) => {
            app.workspace
                .sidebar
                .set_menu(Some(sidebar::Menu::Settings));
        }
        Some(modal::theme_editor::Action::UpdateTheme(theme)) => {
            app.workspace.theme = data::Theme(theme.clone());

            let main_window = app.window.main_window.id;
            app.active_dashboard_mut()
                .theme_updated(main_window, &theme);
        }
        None => {}
    }
    Task::none()
}

pub(crate) fn handle_network_editor(
    app: &mut Flowsurface,
    msg: network_editor::Message,
) -> Task<Message> {
    let action = app.network_editor.update(msg, &app.network_config);

    match action {
        Some(network_editor::Action::ApplyProxy(ref proxy)) => {
            if let Some(proxy) = proxy {
                data::config::auth::save_proxy_auth(proxy);
            } else if let Some(ref old_proxy) = app.network_config.proxy {
                data::config::auth::delete_proxy_auth(old_proxy);
            }
            app.network_config.proxy = proxy.clone();

            app.confirm_dialog = app
                .network_config
                .requires_restart_from(&app.running_network_config)
                .then(|| {
                    screen::ConfirmDialog::new(
                        "Proxy changes saved. Restart now to apply?".to_string(),
                        Box::new(Message::RestartRequested(None)),
                    )
                    .with_confirm_btn_text("Restart now".to_string())
                });

            let main_window = app.window.main_window.id;
            let dashboard = app.active_dashboard_mut();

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
            } else if let Some(ref old_url) = app.network_config.server_url {
                data::config::auth::delete_server_token(old_url);
            }
            app.network_config.server_url = url;
            app.network_config.server_auth_token = auth_token;
            app.network_config.trade_fetch_mode = mode;

            app.confirm_dialog = app
                .network_config
                .requires_restart_from(&app.running_network_config)
                .then(|| {
                    screen::ConfirmDialog::new(
                        "Trade fetch mode changed. Restart now to apply?".to_string(),
                        Box::new(Message::RestartRequested(None)),
                    )
                    .with_confirm_btn_text("Restart now".to_string())
                });

            let main_window = app.window.main_window.id;
            let mut active_windows = app
                .active_dashboard()
                .popout
                .keys()
                .copied()
                .collect::<Vec<window::Id>>();
            active_windows.push(main_window);

            return window::collect_window_specs(active_windows, Message::SaveStateRequested);
        }
        Some(network_editor::Action::RequestQuantWheelCode(email)) => {
            let Some(client) = app.quantwheel_gex_client.clone() else {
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
            let Some(client) = app.quantwheel_gex_client.clone() else {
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
            app.network_config.quantwheel_session_cookie = session_cookie.clone();
            app.quantwheel_gex_client = exchange::options::quantwheel::QuantWheelGexClient::new(
                app.network_config.proxy.as_ref(),
                session_cookie.as_deref(),
            )
            .map_err(|error| {
                log::error!("QuantWheel GEX client reinitialization failed: {error}");
                error
            })
            .ok();
            app.gex_coordinator.reconnect();
        }
        Some(network_editor::Action::Exit) => {
            app.workspace
                .sidebar
                .set_menu(Some(sidebar::Menu::Settings));
        }
        None => {}
    }
    Task::none()
}

pub(crate) fn handle_sidebar(
    app: &mut Flowsurface,
    message: crate::screen::dashboard::sidebar::Message,
) -> Task<Message> {
    let (task, action) = app.workspace.sidebar.update(message);

    match action {
        Some(crate::screen::dashboard::sidebar::Action::MenuChanged(Some(
            sidebar::Menu::Network,
        ))) => {
            app.network_editor = NetworkEditor::new(&app.network_config);
        }
        Some(crate::screen::dashboard::sidebar::Action::MenuChanged(_)) => {}
        Some(crate::screen::dashboard::sidebar::Action::AddViewSelected(kind)) => {
            let handles = app.data_sources.exchange.clone();
            let main_window = app.window.main_window.id;
            return app
                .active_dashboard_mut()
                .add_view(&handles, main_window, kind)
                .map(|event| Message::Dashboard {
                    layout_id: None,
                    event,
                });
        }
        Some(crate::screen::dashboard::sidebar::Action::TickerSelected(ticker_info, content)) => {
            let main_window_id = app.window.main_window.id;
            let handles = app.data_sources.exchange.clone();

            let task = {
                if let Some(kind) = content {
                    app.active_dashboard_mut().init_focused_pane(
                        &handles,
                        main_window_id,
                        ticker_info,
                        kind,
                    )
                } else {
                    app.active_dashboard_mut().switch_tickers_in_group(
                        &handles,
                        main_window_id,
                        ticker_info,
                    )
                }
            };

            return task.map(move |msg| Message::Dashboard {
                layout_id: None,
                event: msg,
            });
        }
        Some(crate::screen::dashboard::sidebar::Action::ErrorOccurred(err)) => {
            app.notifications.push(Toast::error(err.to_string()));
        }
        Some(crate::screen::dashboard::sidebar::Action::MetadataUpdated) => {
            let main_window = app.window.main_window.id;
            for dashboard in app.workspace.layout_manager.iter_dashboards_mut() {
                dashboard.refresh_market_streams_after_metadata_update(main_window);
            }
        }
        None => {}
    }

    task.map(Message::Sidebar)
}
