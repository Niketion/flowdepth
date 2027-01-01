use std::collections::HashMap;

use crate::app::state::{WindowState, WorkspaceState};
use crate::{Message, connector, debug_terminal, modal, power_guard, screen, window};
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
        )
        .with_motion_preference(self.workspace.motion_preference);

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

pub(crate) fn auto_save_workspace_task(
    workspace: &WorkspaceState,
    window_state: &WindowState,
) -> Task<Message> {
    if !workspace.auto_save_workspaces {
        return Task::none();
    }
    save_state_task(workspace, window_state)
}

/// Schedules a saved-state write regardless of the workspace auto-save toggle.
pub(crate) fn save_state_task(
    workspace: &WorkspaceState,
    window_state: &WindowState,
) -> Task<Message> {
    let mut active_windows = workspace
        .active_dashboard()
        .popout
        .keys()
        .copied()
        .collect::<Vec<window::Id>>();
    active_windows.push(window_state.main_window.id);
    window::collect_window_specs(active_windows, Message::SaveStateRequested)
}
