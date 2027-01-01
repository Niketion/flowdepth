use crate::app::persistence::auto_save_workspace_task;
use crate::app::state::{WindowState, WorkspaceState};
use crate::{
    LayoutId, Message, layout, modal, notify::Notifications, screen, screen::dashboard,
    template_file_name, widget::toast::Toast, window,
};
use iced::Task;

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
