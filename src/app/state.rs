//! Cohesive concrete state owners for the application shell.

#[cfg(target_os = "windows")]
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[cfg(target_os = "windows")]
use crate::PendingDock;
use crate::{
    Message, StartupLoading, StartupMainWindowTarget, StartupWarning,
    connector::{
        client::DataSources,
        gex::{GexConsumer, GexDataCoordinator},
        iceberg::IcebergDetectorRegistry,
    },
    debug_terminal,
    market_service::MarketConnectivity,
    modal::{self, LayoutManager, audio::AudioStream, network_editor::NetworkEditor},
    screen::{
        self,
        dashboard::{Dashboard, Sidebar},
    },
    window,
    windowing::WindowingMode,
};
use iced::Task;

pub(crate) struct WindowState {
    pub(crate) main_window: window::Window,
    pub(crate) windowing_mode: WindowingMode,
    pub(crate) startup_loading: StartupLoading,
    pub(crate) startup_main_window_target: StartupMainWindowTarget,
    pub(crate) main_window_width: f32,
    pub(crate) main_window_height: f32,
    pub(crate) main_window_minimized: bool,
    pub(crate) motion_clock: Instant,
    pub(crate) closing_startup_window: Option<window::Id>,
    #[cfg(target_os = "windows")]
    pub(crate) closing_main_window: bool,
}

impl WindowState {
    pub(crate) fn is_main_window_visible(&self) -> bool {
        !self.main_window_minimized
    }

    pub(crate) fn advance_motion_clock(&mut self, now: Instant, active: bool) {
        if active {
            self.motion_clock = now;
        }
    }
}

#[cfg(target_os = "windows")]
#[derive(Default)]
pub(crate) struct DockingState {
    pub(crate) pending_docks: HashMap<window::Id, PendingDock>,
    pub(crate) retry_docks:
        HashMap<(uuid::Uuid, window::docking::peer::Remote), Arc<window::docking::peer::Offer>>,
    pub(crate) dock_receipts: window::docking::peer::Receipts,
}

pub(crate) struct WorkspaceState {
    pub(crate) layout_manager: LayoutManager,
    pub(crate) sidebar: Sidebar,
    pub(crate) save_state_enabled: bool,
    pub(crate) theme: data::Theme,
    pub(crate) favorite_drawing_tools: Vec<data::chart::kline::drawing::DrawingTool>,
    pub(crate) auto_save_workspaces: bool,
    pub(crate) restore_last_workspace: bool,
    pub(crate) motion_preference: Option<data::MotionPreference>,
    pub(crate) os_reduced_motion: bool,
}

pub(crate) struct MarketServices {
    pub(crate) data_sources: Arc<DataSources>,
    pub(crate) audio_stream: AudioStream,
    pub(crate) market_connectivity: MarketConnectivity,
    pub(crate) iceberg_detectors: IcebergDetectorRegistry,
}

pub(crate) struct GexServices {
    pub(crate) gex_coordinator: GexDataCoordinator,
    pub(crate) deribit_options_client: Option<exchange::options::deribit::DeribitOptionsClient>,
    pub(crate) quantwheel_gex_client: Option<exchange::options::quantwheel::QuantWheelGexClient>,
    pub(crate) derive_options_client: Option<exchange::options::derive::DeriveOptionsClient>,
    pub(crate) gex_monitor_client: Option<exchange::options::gex_monitor::GexMonitorClient>,
    pub(crate) last_synced_gex_revision: Option<u64>,
    pub(crate) last_synced_gex_layout: Option<uuid::Uuid>,
    pub(crate) last_periodic_gex_sync: Option<std::time::Instant>,
    pub(crate) last_submitted_consumers: Vec<GexConsumer>,
}

pub(crate) struct ModalState {
    pub(crate) command_palette: modal::command_palette::CommandPalette,
    pub(crate) market_switcher: modal::market_switcher::MarketSwitcher,
    pub(crate) confirm_dialog: Option<screen::ConfirmDialog<Message>>,
    pub(crate) startup_warning: Option<StartupWarning>,
    pub(crate) network_editor: NetworkEditor,
    pub(crate) debug_terminal: debug_terminal::State,
    pub(crate) settings_page: screen::settings_page::SettingsPageState,
}

pub(crate) struct SettingsState {
    pub(crate) settings: modal::settings::Settings,
    pub(crate) network_config: data::Network,
    pub(crate) running_network_config: data::Network,
    pub(crate) update: crate::update::UpdateState,
}

impl WorkspaceState {
    pub(crate) fn effective_motion_preference(&self) -> data::MotionPreference {
        crate::style::motion::effective_preference(self.motion_preference, self.os_reduced_motion)
    }

    pub(crate) fn motion_context(
        &self,
        window_visible: bool,
        now: Instant,
    ) -> crate::style::motion::MotionContext {
        crate::style::motion::MotionContext::new(
            self.effective_motion_preference(),
            window_visible,
            now,
        )
    }

    pub(crate) fn active_dashboard(&self) -> &Dashboard {
        let active_layout = self
            .layout_manager
            .active_layout_id()
            .expect("No active layout");
        self.layout_manager
            .get(active_layout.unique)
            .map(|layout| &layout.dashboard)
            .expect("No active dashboard")
    }

    pub(crate) fn active_dashboard_mut(&mut self) -> &mut Dashboard {
        let active_layout = self
            .layout_manager
            .active_layout_id()
            .expect("No active layout");
        self.layout_manager
            .get_mut(active_layout.unique)
            .map(|layout| &mut layout.dashboard)
            .expect("No active dashboard")
    }

    pub(crate) fn active_workspace_market(
        &self,
        _main_window: window::Id,
    ) -> Option<exchange::TickerInfo> {
        let layout = self
            .layout_manager
            .active_layout_id()
            .and_then(|id| self.layout_manager.get(id.unique))?;
        layout
            .market
            .and_then(|ticker| self.sidebar.ticker_info(&ticker))
            .or_else(|| layout.dashboard.workspace_market())
    }

    pub(crate) fn switch_active_workspace_market(
        &mut self,
        handles: &exchange::adapter::AdapterHandles,
        main_window: window::Id,
        target: exchange::TickerInfo,
    ) -> Task<Message> {
        let Some(layout_uid) = self
            .layout_manager
            .active_layout_id()
            .map(|layout| layout.unique)
        else {
            return Task::none();
        };
        let Some(layout) = self.layout_manager.get_mut(layout_uid) else {
            return Task::none();
        };
        layout.market = Some(target.ticker);
        layout
            .dashboard
            .switch_workspace_market(handles, main_window, target)
            .map(move |event| Message::Dashboard {
                layout_id: Some(layout_uid),
                event,
            })
    }

    pub(crate) fn load_layout(
        &mut self,
        window_state: &WindowState,
        layout_uid: uuid::Uuid,
        main_window: window::Id,
    ) -> Task<Message> {
        if let Err(err) = self.layout_manager.set_active_layout(layout_uid) {
            log::error!("Failed to set active layout: {}", err);
            return Task::none();
        }

        let favorites = self.favorite_drawing_tools.clone();
        if let Some(layout) = self.layout_manager.get_mut(layout_uid) {
            layout.dashboard.sync_favorite_drawing_tools(&favorites);
        }

        self.layout_manager
            .park_inactive_layouts(layout_uid, main_window);

        let windowing_mode = window_state.windowing_mode;
        let open_native_popouts = !window_state.startup_loading.is_active();
        self.layout_manager
            .get_mut(layout_uid)
            .map(|layout| {
                layout
                    .dashboard
                    .load_layout(main_window, windowing_mode, open_native_popouts)
                    .map(move |msg| Message::Dashboard {
                        layout_id: Some(layout_uid),
                        event: msg,
                    })
            })
            .unwrap_or_else(|| {
                log::error!("Active layout missing after selection: {}", layout_uid);
                Task::none()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn test_window_state(motion_clock: Instant) -> WindowState {
        WindowState {
            main_window: window::Window::new(window::Id::unique()),
            windowing_mode: WindowingMode::SingleWindowEmbedded,
            startup_loading: StartupLoading::new(),
            startup_main_window_target: StartupMainWindowTarget {
                position: window::Position::Centered,
                size: window::default_size(),
            },
            main_window_width: 1280.0,
            main_window_height: 720.0,
            main_window_minimized: false,
            motion_clock,
            closing_startup_window: None,
            #[cfg(target_os = "windows")]
            closing_main_window: false,
        }
    }

    #[test]
    fn motion_clock_only_advances_when_decorative_motion_is_active() {
        let initial = Instant::now();
        let later = initial + Duration::from_millis(16);
        let mut state = test_window_state(initial);

        state.advance_motion_clock(later, false);
        assert_eq!(state.motion_clock, initial);

        state.advance_motion_clock(later, true);
        assert_eq!(state.motion_clock, later);

        state.advance_motion_clock(later + Duration::from_millis(16), false);
        assert_eq!(state.motion_clock, later);
    }
}
