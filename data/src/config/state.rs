use super::ScaleFactor;
use super::motion::MotionPreference;
use super::sidebar::Sidebar;
use super::timezone::UserTimezone;
use crate::config::network::Network;
use crate::layout::WindowSpec;
use crate::{AudioStream, Layout, Theme};

use serde::{Deserialize, Serialize};

pub const CURRENT_SAVED_STATE_VERSION: u32 = 1;

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Layouts {
    pub layouts: Vec<Layout>,
    pub active_layout: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct State {
    pub saved_state_version: u32,
    pub layout_manager: Layouts,
    pub selected_theme: Theme,
    pub main_window: Option<WindowSpec>,
    pub timezone: UserTimezone,
    pub sidebar: Sidebar,
    pub scale_factor: ScaleFactor,
    pub audio_cfg: AudioStream,
    pub network: Network,
    pub size_in_quote_ccy: exchange::SizeUnit,
    pub debug_terminal_enabled: bool,
    pub cache_market_metadata: bool,
    #[serde(default)]
    pub favorite_drawing_tools: Vec<crate::chart::kline::drawing::DrawingTool>,
    #[serde(default = "default_true")]
    pub automatic_update_checks: bool,
    #[serde(default)]
    pub dismissed_update_version: Option<String>,
    #[serde(default = "default_true")]
    pub auto_save_workspaces: bool,
    #[serde(default = "default_true")]
    pub restore_last_workspace: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_preference: Option<MotionPreference>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            saved_state_version: CURRENT_SAVED_STATE_VERSION,
            layout_manager: Layouts::default(),
            selected_theme: Theme::default(),
            main_window: None,
            timezone: UserTimezone::default(),
            sidebar: Sidebar::default(),
            scale_factor: ScaleFactor::default(),
            audio_cfg: AudioStream::default(),
            network: Network::default(),
            size_in_quote_ccy: exchange::SizeUnit::Base,
            debug_terminal_enabled: false,
            cache_market_metadata: false,
            automatic_update_checks: true,
            dismissed_update_version: None,
            auto_save_workspaces: true,
            restore_last_workspace: true,
            favorite_drawing_tools: Vec::new(),
            motion_preference: None,
        }
    }
}

impl State {
    pub fn from_parts(
        layout_manager: Layouts,
        selected_theme: Theme,
        main_window: Option<WindowSpec>,
        timezone: UserTimezone,
        sidebar: Sidebar,
        scale_factor: ScaleFactor,
        audio_cfg: AudioStream,
        network: Network,
        volume_size_unit: exchange::SizeUnit,
        debug_terminal_enabled: bool,
        cache_market_metadata: bool,
    ) -> Self {
        State {
            saved_state_version: CURRENT_SAVED_STATE_VERSION,
            layout_manager,
            selected_theme: Theme(selected_theme.0),
            main_window,
            timezone,
            sidebar,
            scale_factor,
            audio_cfg,
            network,
            size_in_quote_ccy: volume_size_unit,
            debug_terminal_enabled,
            cache_market_metadata,
            automatic_update_checks: true,
            dismissed_update_version: None,
            auto_save_workspaces: true,
            restore_last_workspace: true,
            favorite_drawing_tools: Vec::new(),
            motion_preference: None,
        }
    }

    pub fn with_motion_preference(mut self, preference: Option<MotionPreference>) -> Self {
        self.motion_preference = preference;
        self
    }

    pub fn with_workspace_preferences(
        mut self,
        auto_save_workspaces: bool,
        restore_last_workspace: bool,
    ) -> Self {
        self.auto_save_workspaces = auto_save_workspaces;
        self.restore_last_workspace = restore_last_workspace;
        self
    }

    pub fn with_update_preferences(
        mut self,
        automatic_update_checks: bool,
        dismissed_update_version: Option<String>,
    ) -> Self {
        self.automatic_update_checks = automatic_update_checks;
        self.dismissed_update_version = dismissed_update_version;
        self
    }

    pub fn with_favorite_drawing_tools(
        mut self,
        tools: Vec<crate::chart::kline::drawing::DrawingTool>,
    ) -> Self {
        self.favorite_drawing_tools =
            crate::chart::kline::drawing::sanitize_favorite_drawing_tools(tools);
        self
    }
}
