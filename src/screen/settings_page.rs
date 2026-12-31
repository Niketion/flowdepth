//! First-class main-window Settings Page replacing the legacy Settings popover.

use std::borrow::Cow;

use crate::{
    Message as AppMessage,
    layout::presets::WorkspacePreset,
    market_service::ConnectivityPhase,
    modal::{
        self, LayoutManager,
        audio::AudioStream,
        network_editor::NetworkEditor,
        pane::mini_tickers_list::{self, MiniPanel, RowSelection},
    },
    screen::dashboard::{sidebar, tickers_table::TickersTable},
    style::{self, UiTokens, text_size},
    update::{ReleaseAvailability, UpdateCheckStatus, UpdateOutcome},
    version,
    widget::{
        column_drag, pick_list,
        workspace_preview::{self, PreviewNode},
    },
};
use data::{
    config::{
        MAX_SCALE, MIN_SCALE,
        theme::{mix_color, predefined_themes},
    },
    layout::WorkspaceTemplateId,
    sidebar as sidebar_config,
};
use exchange::{SizeUnit, TickerInfo};
use iced::{
    Alignment, Element, Length, Theme, padding,
    widget::{
        button, column, container, responsive, row, rule, scrollable, text, text_input, toggler,
    },
};

const NAV_WIDTH: f32 = 240.0;
const CONTENT_MAX_WIDTH: f32 = 860.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
const CONTROL_HEIGHT: f32 = 30.0;
const THEME_GALLERY_GAP: f32 = 10.0;
const THEME_GALLERY_CARD_HEIGHT: f32 = 90.0;
const THEME_GALLERY_CARD_PADDING: f32 = 12.0;
const THEME_GALLERY_SWATCH_HEIGHT: f32 = 26.0;
const THEME_GALLERY_MIN_THREE_COLUMNS_WIDTH: f32 = 660.0;
const THEME_GALLERY_MIN_TWO_COLUMNS_WIDTH: f32 = 420.0;
const CHROME_NAV_RAIL_WIDTH: f32 = 44.0;
const CHROME_NAV_GAP_PADDING: f32 = 24.0;
const SETTINGS_NAV_WIDTH: f32 = 241.0;
const CONTENT_OUTER_PADDING: f32 = 56.0;
const SECTION_CARD_PADDING: f32 = 32.0;
const TEMPLATE_GALLERY_GAP: f32 = 10.0;
const TEMPLATE_GALLERY_CARD_PADDING: f32 = 12.0;
const TEMPLATE_GALLERY_PREVIEW_HEIGHT: f32 = 104.0;
const TEMPLATE_GALLERY_MIN_THREE_COLUMNS_WIDTH: f32 = 660.0;
const TEMPLATE_MARKET_PICKER_HEIGHT: f32 = 240.0;
const WORKSPACE_TAB_HEIGHT: f32 = 32.0;
const MAX_WORKSPACE_NAME_CHARS: usize = 36;
const WORKSPACE_CARD_PREVIEW_WIDTH: f32 = 88.0;
const WORKSPACE_CARD_PREVIEW_HEIGHT: f32 = 56.0;
const WORKSPACE_CARD_DRAG_HANDLE_WIDTH: f32 = 14.0;
const WORKSPACE_CARD_ACTIONS_INSET: f32 = WORKSPACE_CARD_DRAG_HANDLE_WIDTH + 12.0 + 100.0;
const WORKSPACE_MARKET_PICKER_HEIGHT: f32 = 220.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsCategory {
    #[default]
    General,
    Appearance,
    WorkspacesLayouts,
    MarketDataConnections,
    ChartsOrderFlow,
    IndicatorsAnalytics,
    AudioNotifications,
    StorageCache,
    Diagnostics,
    About,
}

impl SettingsCategory {
    pub const ALL: [Self; 10] = [
        Self::General,
        Self::Appearance,
        Self::WorkspacesLayouts,
        Self::MarketDataConnections,
        Self::ChartsOrderFlow,
        Self::IndicatorsAnalytics,
        Self::AudioNotifications,
        Self::StorageCache,
        Self::Diagnostics,
        Self::About,
    ];

    pub const GROUPS: [&'static str; 3] = ["Interface", "Data & Trading", "System"];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::WorkspacesLayouts => "Workspaces & Layouts",
            Self::MarketDataConnections => "Market Data & Connections",
            Self::ChartsOrderFlow => "Charts & Order Flow",
            Self::IndicatorsAnalytics => "Indicators & Analytics",
            Self::AudioNotifications => "Audio & Notifications",
            Self::StorageCache => "Storage & Cache",
            Self::Diagnostics => "Diagnostics",
            Self::About => "About",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Core preferences, timezone, scale, and sidebar placement.",
            Self::Appearance => "Choose the application theme.",
            Self::WorkspacesLayouts => "Saved workspaces and workspace templates for this window.",
            Self::MarketDataConnections => {
                "Display units, metadata cache, network proxy, trade fetch, and QuantWheel."
            }
            Self::ChartsOrderFlow => "Global defaults and per-pane chart configuration.",
            Self::IndicatorsAnalytics => {
                "QuantWheel connection and per-pane indicator configuration."
            }
            Self::AudioNotifications => "Playback volume, stream alerts, and trigger thresholds.",
            Self::StorageCache => "Market-data cache and data folder.",
            Self::Diagnostics => "Debug terminal, connectivity health, and runtime diagnostics.",
            Self::About => "Version, build information, license, and attribution.",
        }
    }

    pub fn icon(self) -> style::icons::UiIcon {
        use style::icons::UiIcon;
        match self {
            Self::General => UiIcon::Sliders,
            Self::Appearance => UiIcon::Palette,
            Self::WorkspacesLayouts => UiIcon::Grid,
            Self::MarketDataConnections => UiIcon::Globe,
            Self::ChartsOrderFlow => UiIcon::Candles,
            Self::IndicatorsAnalytics => UiIcon::Activity,
            Self::AudioNotifications => UiIcon::Bell,
            Self::StorageCache => UiIcon::Database,
            Self::Diagnostics => UiIcon::Terminal,
            Self::About => UiIcon::Info,
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            Self::General | Self::Appearance | Self::WorkspacesLayouts => "Interface",
            Self::MarketDataConnections
            | Self::ChartsOrderFlow
            | Self::IndicatorsAnalytics
            | Self::AudioNotifications => "Data & Trading",
            Self::StorageCache | Self::Diagnostics | Self::About => "System",
        }
    }

    fn search_keywords(self) -> &'static [&'static str] {
        match self {
            Self::General => &[
                "timezone",
                "time zone",
                "utc",
                "local",
                "interface scale",
                "scale",
                "zoom",
                "sidebar position",
                "left",
                "right",
            ],
            Self::Appearance => &[
                "theme",
                "appearance",
                "colors",
                "palette",
                "obsidian",
                "classic",
                "dark",
                "light",
            ],
            Self::WorkspacesLayouts => &[
                "workspace",
                "workspaces",
                "layouts",
                "layout manager",
                "presets",
                "templates",
                "starter presets",
                "saved layouts",
                "saved workspaces",
                "workspace templates",
                "blank workspace",
                "new blank layout",
                "import layout",
                "clone",
                "delete",
                "startup layout",
            ],
            Self::MarketDataConnections => &[
                "market data",
                "connections",
                "display",
                "size in quote currency",
                "quote currency",
                "requires restart",
                "cache ticker metadata",
                "metadata cache",
                "refresh now",
                "last updated",
                "network",
                "proxy",
                "server",
                "url",
                "trade fetch mode",
                "quantwheel",
                "feeds",
            ],
            Self::ChartsOrderFlow => &[
                "charts",
                "order flow",
                "orderflow",
                "size unit",
                "footprint",
                "ladder",
                "time and sales",
                "tape",
                "candles",
                "panes",
                "workspace presets",
            ],
            Self::IndicatorsAnalytics => &[
                "indicators",
                "analytics",
                "indicator palette",
                "gex",
                "gamma",
                "studies",
                "quantwheel",
                "command palette",
            ],
            Self::AudioNotifications => &[
                "audio",
                "notifications",
                "sound",
                "volume",
                "alerts",
                "streams",
                "threshold",
                "alert routing",
            ],
            Self::StorageCache => &[
                "storage",
                "cache",
                "data folder",
                "market-data cache",
                "invalidate market-data cache",
                "clear cache",
            ],
            Self::Diagnostics => &[
                "diagnostics",
                "debug terminal",
                "logs",
                "connectivity",
                "streams",
                "phase",
                "offline reason",
                "open data folder",
            ],
            Self::About => &[
                "about",
                "flowdepth",
                "version",
                "commit",
                "github",
                "license",
                "attribution",
                "update",
                "updates",
                "check for updates",
                "release channel",
                "automatic updates",
            ],
        }
    }

    pub fn matches_query(self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return true;
        }
        let mut haystack = format!("{} {}", self.label(), self.subtitle()).to_ascii_lowercase();
        for keyword in self.search_keywords() {
            haystack.push(' ');
            haystack.push_str(keyword);
        }
        query
            .split_whitespace()
            .all(|token| haystack.contains(token))
    }

    pub fn from_sidebar_menu(menu: sidebar_config::Menu) -> Option<Self> {
        match menu {
            sidebar_config::Menu::Network => Some(Self::MarketDataConnections),
            sidebar_config::Menu::Audio => Some(Self::AudioNotifications),
            _ => None,
        }
    }
}

pub fn filtered_categories(query: &str) -> Vec<SettingsCategory> {
    SettingsCategory::ALL
        .into_iter()
        .filter(|category| category.matches_query(query))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalleryNavAction {
    Left,
    Right,
    Up,
    Down,
    Next,
    Prev,
    First,
    Last,
}

pub fn theme_gallery_columns(available_width: f32) -> usize {
    if available_width >= THEME_GALLERY_MIN_THREE_COLUMNS_WIDTH {
        3
    } else if available_width >= THEME_GALLERY_MIN_TWO_COLUMNS_WIDTH {
        2
    } else {
        1
    }
}

pub fn theme_gallery_columns_for_window(window_width: f32) -> usize {
    let available_width = (window_width
        - CHROME_NAV_RAIL_WIDTH
        - CHROME_NAV_GAP_PADDING
        - SETTINGS_NAV_WIDTH
        - CONTENT_OUTER_PADDING
        - SECTION_CARD_PADDING)
        .clamp(0.0, CONTENT_MAX_WIDTH - SECTION_CARD_PADDING);
    theme_gallery_columns(available_width)
}

pub fn move_gallery_focus(
    current: Option<usize>,
    active_index: usize,
    count: usize,
    columns: usize,
    action: GalleryNavAction,
) -> usize {
    if count == 0 {
        return 0;
    }

    let columns = columns.max(1);
    let last = count - 1;
    let active = active_index.min(last);

    let Some(current) = current else {
        return match action {
            GalleryNavAction::Left
            | GalleryNavAction::Right
            | GalleryNavAction::Up
            | GalleryNavAction::Down => active,
            GalleryNavAction::Next | GalleryNavAction::First => 0,
            GalleryNavAction::Prev | GalleryNavAction::Last => last,
        };
    };

    let current = current.min(last);
    match action {
        GalleryNavAction::Left => current.saturating_sub(1),
        GalleryNavAction::Right => (current + 1).min(last),
        GalleryNavAction::Up => current.saturating_sub(columns),
        GalleryNavAction::Down => (current + columns).min(last),
        GalleryNavAction::Next => (current + 1) % count,
        GalleryNavAction::Prev => {
            if current == 0 {
                last
            } else {
                current - 1
            }
        }
        GalleryNavAction::First => 0,
        GalleryNavAction::Last => last,
    }
}

pub fn theme_preview_swatches(theme: &Theme) -> [iced::Color; 8] {
    let tokens = UiTokens::from_theme(theme);
    [
        tokens.app_bg,
        tokens.panel_bg,
        tokens.elevated_bg,
        tokens.text_primary,
        tokens.accent,
        tokens.positive,
        tokens.negative,
        tokens.highlight,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspacesTab {
    #[default]
    Saved,
    Templates,
}

impl WorkspacesTab {
    pub const ALL: [Self; 2] = [Self::Saved, Self::Templates];

    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => "Saved Workspaces",
            Self::Templates => "Templates",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateCardSpec {
    pub template: WorkspaceTemplateId,
    pub name: &'static str,
    pub description: &'static str,
}

pub const WORKSPACE_TEMPLATE_CATALOG: [TemplateCardSpec; 5] = [
    TemplateCardSpec {
        template: WorkspaceTemplateId::FullWorkspace,
        name: "Full Workspace",
        description: "All eight view types in one starter workspace.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::ScalpingOrderFlow,
        name: "Scalping Flow",
        description: "Candlestick, footprint, heatmap, DOM and tape on one market.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::MarketStructure,
        name: "Market Structure",
        description: "Price structure, liquidity heatmap, comparison and news.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::OptionsIntelligence,
        name: "Options Intelligence",
        description: "GEX overlay, standalone GEX chart, DOM and news.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::Blank,
        name: "Blank Workspace",
        description: "Empty single-pane workspace ready to customize.",
    },
];

impl TemplateCardSpec {
    pub fn preview_node(self) -> PreviewNode {
        match WorkspacePreset::from_template_id(self.template) {
            Some(preset) => PreviewNode::from_preset(preset),
            None => PreviewNode::blank(),
        }
    }

    pub fn pane_count(self) -> usize {
        self.preview_node().pane_count()
    }

    pub fn pane_label(self) -> String {
        let count = self.pane_count();
        format!("{count} {}", if count == 1 { "panel" } else { "panels" })
    }
}

pub fn template_spec(template: WorkspaceTemplateId) -> Option<TemplateCardSpec> {
    WORKSPACE_TEMPLATE_CATALOG
        .into_iter()
        .find(|spec| spec.template == template)
}

pub fn template_short_name(template: WorkspaceTemplateId) -> &'static str {
    template_spec(template).map_or("Workspace", |spec| spec.name)
}

pub fn suggested_template_name(
    template: WorkspaceTemplateId,
    market: Option<TickerInfo>,
) -> String {
    crate::modal::layout_manager::suggested_template_name(template_short_name(template), market)
}

pub fn template_gallery_columns(available_width: f32) -> usize {
    if available_width >= TEMPLATE_GALLERY_MIN_THREE_COLUMNS_WIDTH {
        3
    } else {
        2
    }
}

#[derive(Debug, Clone, Default)]
pub struct TemplateGalleryState {
    pub selected_template: Option<WorkspaceTemplateId>,
    pub name: String,
    pub name_edited: bool,
    pub market: Option<TickerInfo>,
    pub market_picker_open: bool,
    pub market_panel: MiniPanel,
}

impl TemplateGalleryState {
    pub fn selected_spec(&self) -> Option<TemplateCardSpec> {
        self.selected_template.and_then(template_spec)
    }

    pub fn effective_market(&self, active_market: Option<TickerInfo>) -> TickerInfo {
        self.market
            .or(active_market)
            .unwrap_or_else(crate::layout::presets::default_ticker)
    }

    pub fn refresh_name(&mut self, active_market: Option<TickerInfo>) {
        if self.name_edited {
            return;
        }
        if let Some(template) = self.selected_template {
            self.name =
                suggested_template_name(template, Some(self.effective_market(active_market)));
        }
    }
}

pub enum Action {
    ToggleFavorite(exchange::Ticker),
}

#[derive(Debug, Clone, Default)]
pub struct SettingsPageState {
    pub open: bool,
    pub category: SettingsCategory,
    pub search_query: String,
    pub focused_theme_index: Option<usize>,
    pub workspaces_tab: WorkspacesTab,
    pub template_gallery: TemplateGalleryState,
}

impl SettingsPageState {
    pub fn update(&mut self, message: Message) {
        let _ = self.update_with_market_action(message, None);
    }

    #[cfg(test)]
    pub fn update_with_market(&mut self, message: Message, active_market: Option<TickerInfo>) {
        let _ = self.update_with_market_action(message, active_market);
    }

    pub fn update_with_market_action(
        &mut self,
        message: Message,
        active_market: Option<TickerInfo>,
    ) -> Option<Action> {
        let mut action = None;
        match message {
            Message::Open(category) => {
                self.open = true;
                if let Some(category) = category {
                    self.category = category;
                    if category == SettingsCategory::WorkspacesLayouts {
                        self.workspaces_tab = WorkspacesTab::Saved;
                    }
                }
                self.search_query.clear();
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
            }
            Message::OpenWorkspaces(tab) => {
                self.open = true;
                self.category = SettingsCategory::WorkspacesLayouts;
                self.workspaces_tab = tab;
                self.search_query.clear();
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
            }
            Message::Close => {
                self.open = false;
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
            }
            Message::SelectCategory(category) => {
                self.open = true;
                self.category = category;
                if category == SettingsCategory::WorkspacesLayouts {
                    self.workspaces_tab = WorkspacesTab::Saved;
                }
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
            }
            Message::SelectWorkspacesTab(tab) => {
                self.workspaces_tab = tab;
                if tab != WorkspacesTab::Templates {
                    self.template_gallery.market_picker_open = false;
                }
            }
            Message::SelectTemplate(template) => {
                if template_spec(template).is_some() {
                    self.template_gallery.selected_template = Some(template);
                    self.template_gallery.market_picker_open = false;
                }
            }
            Message::TemplateNameChanged(name) => {
                self.template_gallery.name = name.chars().take(MAX_WORKSPACE_NAME_CHARS).collect();
                self.template_gallery.name_edited = true;
            }
            Message::ToggleTemplateMarketPicker => {
                self.template_gallery.market_picker_open =
                    !self.template_gallery.market_picker_open;
            }
            Message::TemplateMarketPicker(message) => {
                match self.template_gallery.market_panel.update(message) {
                    Some(mini_tickers_list::Action::RowSelected(RowSelection::Switch(
                        ticker_info,
                    ))) => {
                        self.template_gallery.market = Some(ticker_info);
                        self.template_gallery.market_picker_open = false;
                    }
                    Some(mini_tickers_list::Action::ToggleFavorite(ticker)) => {
                        action = Some(Action::ToggleFavorite(ticker));
                    }
                    _ => {}
                }
            }
            Message::SearchChanged(query) => self.search_query = query,
            Message::NavigateThemes {
                action,
                columns,
                active_index,
            } => {
                let count = predefined_themes().len();
                self.focused_theme_index = Some(move_gallery_focus(
                    self.focused_theme_index,
                    active_index,
                    count,
                    columns,
                    action,
                ));
            }
            Message::ClearThemeFocus => self.focused_theme_index = None,
        }
        self.template_gallery.refresh_name(active_market);
        action
    }

    pub fn filtered_categories(&self) -> Vec<SettingsCategory> {
        filtered_categories(&self.search_query)
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Open(Option<SettingsCategory>),
    OpenWorkspaces(WorkspacesTab),
    Close,
    SelectCategory(SettingsCategory),
    SelectWorkspacesTab(WorkspacesTab),
    SelectTemplate(WorkspaceTemplateId),
    TemplateNameChanged(String),
    ToggleTemplateMarketPicker,
    TemplateMarketPicker(mini_tickers_list::Message),
    SearchChanged(String),
    NavigateThemes {
        action: GalleryNavAction,
        columns: usize,
        active_index: usize,
    },
    ClearThemeFocus,
}

pub struct SettingsPageContext<'a> {
    pub state: &'a SettingsPageState,
    pub current_theme: &'a Theme,
    pub network_editor: &'a NetworkEditor,
    pub network_config: &'a data::Network,
    pub audio_stream: &'a AudioStream,
    pub layout_manager: &'a LayoutManager,
    pub tickers_table: &'a TickersTable,
    pub active_workspace_market: Option<TickerInfo>,
    pub timezone: data::UserTimezone,
    pub ui_scale_factor: data::ScaleFactor,
    pub sidebar_position: sidebar_config::Position,
    pub volume_size_unit: SizeUnit,
    pub cache_enabled: bool,
    pub metadata_loading: bool,
    pub metadata_last_update: Option<chrono::DateTime<chrono::Utc>>,
    pub debug_terminal_enabled: bool,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
    pub offline_reason: Option<&'a str>,
    pub active_layout_name: &'a str,
    pub layout_count: usize,
    pub pane_count: usize,
    pub auto_save_workspaces: bool,
    pub restore_last_workspace: bool,
    pub network_restart_pending: bool,
    pub active_streams: Vec<exchange::TickerInfo>,
    pub update_state: &'a crate::update::UpdateState,
}

pub fn view<'a>(ctx: SettingsPageContext<'a>) -> Element<'a, AppMessage> {
    let nav = navigation_column(&ctx);
    let content: Element<'a, AppMessage> = responsive(move |size| {
        let ctx = SettingsPageContext {
            state: ctx.state,
            current_theme: ctx.current_theme,
            network_editor: ctx.network_editor,
            network_config: ctx.network_config,
            audio_stream: ctx.audio_stream,
            layout_manager: ctx.layout_manager,
            tickers_table: ctx.tickers_table,
            active_workspace_market: ctx.active_workspace_market,
            timezone: ctx.timezone,
            ui_scale_factor: ctx.ui_scale_factor,
            sidebar_position: ctx.sidebar_position,
            volume_size_unit: ctx.volume_size_unit,
            cache_enabled: ctx.cache_enabled,
            metadata_loading: ctx.metadata_loading,
            metadata_last_update: ctx.metadata_last_update,
            debug_terminal_enabled: ctx.debug_terminal_enabled,
            connectivity_phase: ctx.connectivity_phase,
            connected_streams: ctx.connected_streams,
            expected_streams: ctx.expected_streams,
            offline_reason: ctx.offline_reason,
            active_layout_name: ctx.active_layout_name,
            layout_count: ctx.layout_count,
            pane_count: ctx.pane_count,
            auto_save_workspaces: ctx.auto_save_workspaces,
            restore_last_workspace: ctx.restore_last_workspace,
            network_restart_pending: ctx.network_restart_pending,
            active_streams: ctx.active_streams.clone(),
            update_state: ctx.update_state,
        };
        content_column(&ctx, size.width)
    })
    .into();
    row![nav, rule::vertical(1.0).style(divider_rule), content]
        .width(Length::Fill)
        .height(Length::Fill)
        .spacing(0)
        .into()
}

fn divider_rule(theme: &Theme) -> rule::Style {
    rule::Style {
        color: UiTokens::from_theme(theme).divider,
        radius: iced::border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

fn navigation_column<'a>(ctx: &SettingsPageContext<'a>) -> Element<'a, AppMessage> {
    let state = ctx.state;
    let back_icon = style::icons::ui_icon_styled(style::icons::UiIcon::ArrowLeft, 14, |theme| {
        UiTokens::from_theme(theme).text_primary
    });
    let back_button = button(
        container(
            row![
                back_icon,
                text("Back to Workspace")
                    .size(text_size::BODY)
                    .font(style::UI_FONT_MEDIUM)
                    .align_y(Alignment::Center)
                    .line_height(1.2),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(padding::left(8.0).right(8.0))
    .style(style::controls::standard_button)
    .on_press(AppMessage::SettingsPage(Message::Close));

    let search = container(
        text_input("Search settings...", &state.search_query)
            .width(Length::Fill)
            .padding(padding::left(8.0).right(8.0).top(6.0).bottom(6.0))
            .size(text_size::CONTROL)
            .style(style::controls::search_input)
            .on_input(|query| AppMessage::SettingsPage(Message::SearchChanged(query))),
    )
    .width(Length::Fill)
    .height(Length::Fixed(CONTROL_HEIGHT))
    .clip(true);

    let heading = column![
        text("Settings")
            .font(style::UI_FONT_SEMIBOLD)
            .size(text_size::SETTINGS_TITLE)
            .style(style::title_text),
        search,
    ]
    .spacing(10)
    .width(Length::Fill);

    let categories = state.filtered_categories();
    let mut list = column![].spacing(2).width(Length::Fill);
    if categories.is_empty() {
        list = list.push(
            container(
                text("No settings match your search.")
                    .size(text_size::SMALL)
                    .style(style::secondary_text)
                    .wrapping(iced::widget::text::Wrapping::Word),
            )
            .padding(padding::top(12.0).left(8.0).right(8.0)),
        );
    } else {
        for group in SettingsCategory::GROUPS {
            let items = categories
                .iter()
                .copied()
                .filter(|category| category.group() == group)
                .collect::<Vec<_>>();
            if items.is_empty() {
                continue;
            }
            list = list.push(
                container(
                    text(group)
                        .size(text_size::META)
                        .font(style::UI_FONT_SEMIBOLD)
                        .style(style::muted_text),
                )
                .padding(padding::top(10.0).bottom(4.0).left(8.0).right(8.0)),
            );
            for category in items {
                let active = category == state.category;
                let icon = style::icons::ui_icon_styled(category.icon(), 16, move |theme| {
                    let tokens = UiTokens::from_theme(theme);
                    if active {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }
                });
                let item = button(
                    row![
                        icon,
                        text(category.label())
                            .size(12.5)
                            .font(style::UI_FONT_MEDIUM)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fixed(NAV_ITEM_HEIGHT))
                .padding(padding::left(8.0).right(8.0))
                .style(move |theme, status| style::controls::nav_item_button(theme, status, active))
                .on_press(AppMessage::SettingsPage(Message::SelectCategory(category)));
                list = list.push(item);
            }
        }
    }

    let list_scroll = scrollable::Scrollable::with_direction(
        list,
        scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(4)),
    )
    .height(Length::Fill);

    container(
        column![back_button, heading, list_scroll]
            .spacing(14)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(NAV_WIDTH))
    .height(Length::Fill)
    .padding(14.0)
    .style(|theme: &Theme| container::Style {
        text_color: Some(UiTokens::from_theme(theme).text_primary),
        background: Some(UiTokens::from_theme(theme).panel_bg.into()),
        ..container::Style::default()
    })
    .into()
}

fn content_column<'a>(
    ctx: &SettingsPageContext<'a>,
    available_width: f32,
) -> Element<'a, AppMessage> {
    let category = ctx.state.category;
    let header = column![
        text(category.label())
            .size(text_size::SETTINGS_TITLE)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        text(category.subtitle())
            .size(text_size::BODY)
            .style(style::secondary_text),
    ]
    .spacing(4)
    .width(Length::Fill);
    let divider = rule::horizontal(1.0).style(divider_rule);

    let content_width = ((available_width - CONTENT_OUTER_PADDING).min(CONTENT_MAX_WIDTH)
        - SECTION_CARD_PADDING)
        .max(0.0);
    let theme_columns = theme_gallery_columns(content_width);

    let mut content = column![header, divider].spacing(18).width(Length::Fill);
    for section in category_sections(ctx, theme_columns, content_width) {
        content = content.push(section);
    }

    let constrained = container(content).width(Length::Fill.max(CONTENT_MAX_WIDTH as u32));
    let scroll = scrollable::Scrollable::with_direction(
        container(constrained).width(Length::Fill).padding(28.0),
        scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(8).scroller_width(6)),
    );

    container(scroll)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|theme: &Theme| container::Style {
            text_color: Some(UiTokens::from_theme(theme).text_primary),
            background: Some(UiTokens::from_theme(theme).app_bg.into()),
            ..container::Style::default()
        })
        .into()
}

fn section_card<'a>(
    title: impl Into<String>,
    description: impl Into<String>,
    rows: Vec<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let mut rows_column = column![].spacing(12).width(Length::Fill);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            rows_column = rows_column.push(rule::horizontal(1.0).style(divider_rule));
        }
        rows_column = rows_column.push(row);
    }
    container(
        column![
            text(title.into())
                .size(text_size::SETTINGS_SECTION)
                .font(style::UI_FONT_SEMIBOLD)
                .style(style::title_text),
            text(description.into())
                .size(text_size::SMALL)
                .style(style::secondary_text)
                .wrapping(iced::widget::text::Wrapping::Word),
            rows_column,
        ]
        .spacing(12)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(16.0)
    .style(style::controls::section_card)
    .into()
}

fn setting_row<'a>(
    title: impl Into<String>,
    description: impl Into<String>,
    control: impl Into<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    row![
        column![
            text(title.into())
                .size(text_size::BODY)
                .font(style::UI_FONT_MEDIUM)
                .style(style::title_text),
            text(description.into())
                .size(text_size::SMALL)
                .style(style::secondary_text)
                .wrapping(iced::widget::text::Wrapping::Word),
        ]
        .spacing(2)
        .width(Length::Fill),
        control.into(),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn value_text<'a>(value: impl Into<String>) -> Element<'a, AppMessage> {
    text(value.into())
        .size(text_size::BODY)
        .font(style::UI_FONT_MEDIUM)
        .style(style::title_text)
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionButtonTone {
    Standard,
    Primary,
    Danger,
}

fn action_button<'a>(
    label: impl Into<String>,
    icon: Option<style::icons::UiIcon>,
    tone: ActionButtonTone,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    let enabled = on_press.is_some();
    let mut content = row![].spacing(6).align_y(Alignment::Center);
    if let Some(icon) = icon {
        content = content.push(style::icons::ui_icon_styled(icon, 14, move |theme| {
            let tokens = UiTokens::from_theme(theme);
            if !enabled {
                tokens.text_disabled
            } else if tone == ActionButtonTone::Danger {
                tokens.destructive
            } else {
                tokens.text_primary
            }
        }));
    }
    content = content.push(
        text(label.into())
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM)
            .align_y(Alignment::Center)
            .line_height(1.2),
    );
    let style: fn(&Theme, button::Status) -> button::Style = match tone {
        ActionButtonTone::Standard => style::controls::standard_button,
        ActionButtonTone::Primary => style::controls::primary_button,
        ActionButtonTone::Danger => style::controls::danger_button,
    };
    let mut control = button(
        container(content)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding([0.0, 12.0])
    .style(style);
    if let Some(message) = on_press {
        control = control.on_press(message);
    }
    control.into()
}

fn standard_button<'a>(
    label: impl Into<String>,
    icon: Option<style::icons::UiIcon>,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    action_button(label, icon, ActionButtonTone::Standard, on_press)
}

fn primary_button<'a>(
    label: impl Into<String>,
    icon: Option<style::icons::UiIcon>,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    action_button(label, icon, ActionButtonTone::Primary, on_press)
}

fn danger_button<'a>(
    label: impl Into<String>,
    icon: Option<style::icons::UiIcon>,
    message: AppMessage,
) -> Element<'a, AppMessage> {
    action_button(label, icon, ActionButtonTone::Danger, Some(message))
}

fn badge<'a>(
    label: impl Into<String>,
    tone: style::controls::BadgeTone,
) -> Element<'a, AppMessage> {
    container(
        text(label.into())
            .size(text_size::META)
            .font(style::UI_FONT_MEDIUM)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(24.0))
    .align_y(Alignment::Center)
    .padding(padding::top(2.0).bottom(2.0).left(8.0).right(8.0))
    .style(move |theme: &Theme| style::controls::badge(theme, tone))
    .into()
}

fn item_card(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.input_bg.into()),
        border: iced::Border {
            radius: style::radius::MD.into(),
            width: 1.0,
            color: tokens.border_default,
        },
        ..container::Style::default()
    }
}

fn category_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    theme_columns: usize,
    content_width: f32,
) -> Vec<Element<'a, AppMessage>> {
    match ctx.state.category {
        SettingsCategory::General => general_sections(ctx),
        SettingsCategory::Appearance => appearance_sections(ctx, theme_columns),
        SettingsCategory::WorkspacesLayouts => workspaces_sections(ctx, content_width),
        SettingsCategory::MarketDataConnections => market_data_sections(ctx),
        SettingsCategory::ChartsOrderFlow => charts_sections(ctx),
        SettingsCategory::IndicatorsAnalytics => indicators_sections(ctx),
        SettingsCategory::AudioNotifications => audio_sections(ctx),
        SettingsCategory::StorageCache => storage_sections(),
        SettingsCategory::Diagnostics => diagnostics_sections(ctx),
        SettingsCategory::About => about_sections(ctx),
    }
}

fn general_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let timezone = pick_list(
        [data::UserTimezone::Utc, data::UserTimezone::Local],
        Some(ctx.timezone),
        AppMessage::SetTimezone,
    );

    let scale_value: f32 = ctx.ui_scale_factor.into();
    let decrease_enabled = scale_value > MIN_SCALE + 0.001;
    let increase_enabled = scale_value < MAX_SCALE - 0.001;
    let stepper_label = |label: &'static str| {
        container(
            text(label)
                .size(text_size::SECTION)
                .font(style::UI_FONT_MEDIUM)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
    };
    let mut decrease = button(
        container(stepper_label("-"))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(CONTROL_HEIGHT))
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(0)
    .style(style::controls::standard_button);
    if decrease_enabled {
        decrease = decrease.on_press(AppMessage::ScaleFactorChanged((scale_value - 0.1).into()));
    }
    let mut increase = button(
        container(stepper_label("+"))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(CONTROL_HEIGHT))
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(0)
    .style(style::controls::standard_button);
    if increase_enabled {
        increase = increase.on_press(AppMessage::ScaleFactorChanged((scale_value + 0.1).into()));
    }
    let stepper: Element<'a, AppMessage> = row![
        decrease,
        text(format!("{:.0}%", scale_value * 100.0))
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        increase,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into();

    let sidebar_position = pick_list(
        [
            sidebar_config::Position::Left,
            sidebar_config::Position::Right,
        ],
        Some(ctx.sidebar_position),
        |position| AppMessage::Sidebar(sidebar::Message::SetSidebarPosition(position)),
    );

    vec![section_card(
        "Interface",
        "Core display and navigation preferences.",
        vec![
            setting_row(
                "Time zone",
                "Used for chart timestamps, tables, and status clocks.",
                timezone,
            ),
            setting_row(
                "Interface scale",
                "Scale the entire application interface in 10% steps.",
                stepper,
            ),
            setting_row(
                "Sidebar position",
                "Place the navigation rail on the left or right edge.",
                sidebar_position,
            ),
        ],
    )]
}

fn appearance_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    columns: usize,
) -> Vec<Element<'a, AppMessage>> {
    let gallery = theme_gallery(ctx, columns);

    vec![section_card(
        "Application theme",
        "Select a theme to update the application shell, settings, and chart surfaces.",
        vec![gallery],
    )]
}

fn theme_gallery<'a>(ctx: &SettingsPageContext<'a>, columns: usize) -> Element<'a, AppMessage> {
    let columns = columns.max(1);
    let themes = predefined_themes();
    let focused_index = ctx.state.focused_theme_index;
    let mut grid = column![].spacing(THEME_GALLERY_GAP).width(Length::Fill);

    for (row_index, row_themes) in themes.chunks(columns).enumerate() {
        let mut grid_row = row![]
            .spacing(THEME_GALLERY_GAP)
            .width(Length::Fill)
            .align_y(Alignment::Start);
        for (column_index, theme) in row_themes.iter().enumerate() {
            let index = row_index * columns + column_index;
            let is_selected = theme == ctx.current_theme;
            let is_focused = focused_index == Some(index);
            grid_row = grid_row.push(theme_gallery_card(theme.clone(), is_selected, is_focused));
        }
        for _ in row_themes.len()..columns {
            grid_row = grid_row.push(iced::widget::Space::new().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn theme_gallery_card<'a>(
    theme: Theme,
    is_selected: bool,
    is_focused: bool,
) -> Element<'a, AppMessage> {
    let preview_tokens = UiTokens::from_theme(&theme);
    let swatches = theme_preview_swatches(&theme);

    let mut top_row = row![
        text(theme.to_string())
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(style::title_text),
        iced::widget::space::horizontal(),
    ]
    .spacing(6.0)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if is_selected {
        top_row = top_row.push(
            row![
                badge("Active", style::controls::BadgeTone::Accent),
                style::icons::ui_icon_styled(style::icons::UiIcon::CheckCircle, 16, |theme| {
                    UiTokens::from_theme(theme).accent
                }),
            ]
            .spacing(6.0)
            .align_y(Alignment::Center),
        );
    }

    let mut preview_row = row![].spacing(4.0).width(Length::Fill);
    for swatch in swatches {
        let border_color = mix_color(preview_tokens.text_primary, swatch, 0.14);
        preview_row = preview_row.push(
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(THEME_GALLERY_SWATCH_HEIGHT))
                .style(move |_: &Theme| container::Style {
                    background: Some(swatch.into()),
                    border: iced::Border {
                        radius: style::radius::SM.into(),
                        width: 1.0,
                        color: border_color,
                    },
                    ..container::Style::default()
                }),
        );
    }

    let content = column![top_row, iced::widget::space::vertical(), preview_row,]
        .spacing(8.0)
        .width(Length::Fill)
        .height(Length::Fill);

    button(content)
        .width(Length::Fill)
        .height(Length::Fixed(THEME_GALLERY_CARD_HEIGHT))
        .padding(THEME_GALLERY_CARD_PADDING)
        .style(move |app_theme: &Theme, status| {
            style::controls::theme_gallery_card(app_theme, status, is_selected, is_focused)
        })
        .on_press(AppMessage::ThemeSelected(theme))
        .into()
}

fn workspaces_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Vec<Element<'a, AppMessage>> {
    let mut sections = vec![workspaces_tab_bar(ctx.state.workspaces_tab)];
    match ctx.state.workspaces_tab {
        WorkspacesTab::Saved => sections.extend(saved_workspaces_sections(ctx)),
        WorkspacesTab::Templates => sections.extend(template_gallery_sections(ctx, content_width)),
    }
    sections
}

fn workspaces_tab_bar<'a>(active: WorkspacesTab) -> Element<'a, AppMessage> {
    let mut tabs = row![].spacing(4).width(Length::Fill);
    for tab in WorkspacesTab::ALL {
        let is_active = tab == active;
        tabs = tabs.push(
            button(
                container(
                    text(tab.label())
                        .size(text_size::BODY)
                        .font(if is_active {
                            style::UI_FONT_SEMIBOLD
                        } else {
                            style::UI_FONT_MEDIUM
                        })
                        .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fixed(WORKSPACE_TAB_HEIGHT))
            .padding(0)
            .style(move |theme, status| style::controls::nav_item_button(theme, status, is_active))
            .on_press(AppMessage::SettingsPage(Message::SelectWorkspacesTab(tab))),
        );
    }
    container(tabs)
        .width(Length::Fill)
        .padding(3.0)
        .style(|theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            container::Style {
                text_color: Some(tokens.text_primary),
                background: Some(tokens.input_bg.into()),
                border: iced::Border {
                    radius: style::radius::MD.into(),
                    width: 1.0,
                    color: tokens.border_default,
                },
                ..Default::default()
            }
        })
        .into()
}

fn workspace_card_style(theme: &Theme, is_active: bool) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            if is_active {
                tokens.accent_subtle
            } else {
                tokens.input_bg
            }
            .into(),
        ),
        border: iced::Border {
            radius: style::radius::MD.into(),
            width: 1.0,
            color: if is_active {
                tokens.accent.scale_alpha(0.7)
            } else {
                tokens.border_default
            },
        },
        ..container::Style::default()
    }
}

fn saved_workspaces_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let active_id = ctx
        .layout_manager
        .active_layout_id()
        .map(|layout| layout.unique);
    let count = ctx.layout_count;
    let saved_label = format!(
        "{count} saved {}",
        if count == 1 {
            "workspace"
        } else {
            "workspaces"
        }
    );
    let top_bar: Element<'a, AppMessage> = container(
        row![
            text(saved_label)
                .size(text_size::SMALL)
                .style(style::secondary_text),
            iced::widget::space::horizontal(),
            standard_button(
                "New blank workspace",
                Some(style::icons::UiIcon::Plus),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::AddLayout
                )),
            ),
            standard_button(
                "Create from template",
                Some(style::icons::UiIcon::Layers),
                Some(AppMessage::SettingsPage(Message::SelectWorkspacesTab(
                    WorkspacesTab::Templates
                ))),
            ),
            standard_button(
                "Import workspace",
                Some(style::icons::UiIcon::Folder),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ImportLayout,
                )),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .into();

    let can_delete = ctx.layout_manager.layouts.len() > 1;
    let mut rows: Vec<Element<'a, AppMessage>> =
        Vec::with_capacity(ctx.layout_manager.layouts.len());
    for layout in &ctx.layout_manager.layouts {
        let id = layout.id.unique;
        let is_active = active_id == Some(id);
        let preview = workspace_preview::view(
            layout.dashboard.layout_preview(),
            WORKSPACE_CARD_PREVIEW_WIDTH,
            WORKSPACE_CARD_PREVIEW_HEIGHT,
            is_active,
        );
        let rename_draft = ctx
            .layout_manager
            .renaming_layout()
            .filter(|(rename_id, _)| *rename_id == id)
            .map(|(_, draft)| draft);
        let picker_panel = ctx
            .layout_manager
            .market_picker_state()
            .filter(|(source, _)| *source == id)
            .map(|(_, panel)| panel);

        let drag_handle = container(style::icons::ui_icon_styled(
            style::icons::UiIcon::MoreHorizontal,
            14,
            |theme| UiTokens::from_theme(theme).text_muted,
        ))
        .width(Length::Fixed(WORKSPACE_CARD_DRAG_HANDLE_WIDTH))
        .height(Length::Fixed(WORKSPACE_CARD_PREVIEW_HEIGHT))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

        let info: Element<'a, AppMessage> = if let Some(draft) = rename_draft {
            row![
                text_input("Workspace name", draft)
                    .on_input(|value| AppMessage::Layouts(
                        modal::layout_manager::Message::RenameChanged(value),
                    ))
                    .on_submit(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameSubmit,
                    ))
                    .padding(padding::top(6.0).bottom(6.0).left(10.0).right(10.0))
                    .size(text_size::BODY)
                    .style(style::controls::text_input)
                    .width(Length::Fill),
                standard_button(
                    "Save",
                    None,
                    Some(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameSubmit,
                    )),
                ),
                standard_button(
                    "Cancel",
                    None,
                    Some(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameCancel,
                    )),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
        } else {
            column![
                text(layout.id.name.clone())
                    .size(text_size::BODY)
                    .font(style::UI_FONT_SEMIBOLD)
                    .style(style::title_text)
                    .wrapping(iced::widget::text::Wrapping::None),
                text(modal::layout_manager::workspace_subtitle(layout))
                    .size(text_size::SMALL)
                    .style(style::secondary_text)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(2)
            .width(Length::Fill)
            .into()
        };

        let switch_control: Element<'a, AppMessage> = if is_active {
            badge("Active", style::controls::BadgeTone::Accent)
        } else {
            standard_button(
                "Switch",
                None,
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::SelectActive(id),
                )),
            )
        };

        let header = row![drag_handle, preview, info, switch_control]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        let mut card = column![header].spacing(10).width(Length::Fill);

        if rename_draft.is_none() {
            let mut actions = row![].spacing(6).align_y(Alignment::Center);
            actions = actions.push(standard_button(
                "Rename",
                Some(style::icons::UiIcon::Edit),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::StartRename(id),
                )),
            ));
            actions = actions.push(standard_button(
                "Duplicate",
                Some(style::icons::UiIcon::Copy),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::CloneLayout(id),
                )),
            ));
            actions = actions.push(standard_button(
                "Duplicate with market",
                Some(style::icons::UiIcon::Globe),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ToggleMarketPicker(id),
                )),
            ));
            if layout.template_source.is_some() {
                let reset_dialog = crate::screen::ConfirmDialog::new(
                    format!(
                        "Reset \"{}\" to its template? This replaces its panes with a fresh build of the template. Workspace name and market stay the same.",
                        layout.id.name
                    ),
                    Box::new(AppMessage::Layouts(
                        modal::layout_manager::Message::ResetToTemplate(id),
                    )),
                )
                .with_confirm_btn_text("Reset to template".to_string());
                actions = actions.push(standard_button(
                    "Reset to template",
                    Some(style::icons::UiIcon::Refresh),
                    Some(AppMessage::ToggleDialogModal(Some(reset_dialog))),
                ));
            }
            actions = actions.push(standard_button(
                "Export",
                Some(style::icons::UiIcon::Download),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ExportLayout(id),
                )),
            ));
            let delete_message = can_delete
                .then(|| AppMessage::Layouts(modal::layout_manager::Message::RemoveLayout(id)));
            actions = actions.push(action_button(
                "Delete",
                Some(style::icons::UiIcon::Trash),
                ActionButtonTone::Danger,
                delete_message,
            ));
            card = card.push(
                container(actions)
                    .width(Length::Fill)
                    .padding(padding::left(WORKSPACE_CARD_ACTIONS_INSET)),
            );

            if let Some(panel) = picker_panel {
                let picker = panel.view(ctx.tickers_table, None, None).map(|message| {
                    AppMessage::Layouts(modal::layout_manager::Message::MarketPicker(message))
                });
                card = card.push(
                    container(
                        column![
                            text(format!(
                                "Choose a market for a copy of \"{}\".",
                                layout.id.name
                            ))
                            .size(text_size::SMALL)
                            .style(style::secondary_text),
                            container(picker)
                                .width(Length::Fill)
                                .height(Length::Fixed(WORKSPACE_MARKET_PICKER_HEIGHT))
                                .clip(true),
                        ]
                        .spacing(6)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding(padding::left(WORKSPACE_CARD_ACTIONS_INSET)),
                );
            }
        }

        rows.push(
            container(card)
                .width(Length::Fill)
                .padding(padding::top(10.0).bottom(10.0).right(12.0))
                .style(move |theme: &Theme| workspace_card_style(theme, is_active))
                .into(),
        );
    }

    let workspace_list: Element<'a, AppMessage> = column_drag::Column::with_children(rows)
        .width(Length::Fill)
        .on_drag(|event| AppMessage::Layouts(modal::layout_manager::Message::Reorder(event)))
        .spacing(10)
        .into();

    let auto_save_toggle: Element<'a, AppMessage> = toggler(ctx.auto_save_workspaces)
        .on_toggle(AppMessage::SetAutoSaveWorkspaces)
        .style(style::controls::toggler)
        .into();
    let restore_toggle: Element<'a, AppMessage> = toggler(ctx.restore_last_workspace)
        .on_toggle(AppMessage::SetRestoreLastWorkspace)
        .style(style::controls::toggler)
        .into();

    vec![
        section_card(
            "Saved Workspaces",
            "Drag cards to reorder. Switch, rename, duplicate, reset, export, or remove workspaces. Opening Workspaces keeps the active workspace loaded.",
            vec![top_bar, workspace_list],
        ),
        section_card(
            "Workspace Preferences",
            "Control how workspace changes and startup selection are handled.",
            vec![
                setting_row(
                    "Auto-save workspaces",
                    "Save workspace changes, reorders, renames, deletions, and market switches automatically.",
                    auto_save_toggle,
                ),
                setting_row(
                    "Restore last active workspace on startup",
                    "Reopen the workspace that was active at exit. When off, Flowdepth starts with the first workspace.",
                    restore_toggle,
                ),
                setting_row(
                    "Switch workspaces",
                    "Press Ctrl+1 through Ctrl+9 to jump directly to a saved workspace by position.",
                    value_text("Ctrl+1–9"),
                ),
            ],
        ),
    ]
}

fn template_gallery_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Vec<Element<'a, AppMessage>> {
    let content = column![
        template_gallery(ctx, content_width),
        template_creation_area(ctx)
    ]
    .spacing(14)
    .width(Length::Fill)
    .into();
    vec![section_card(
        "Workspace Templates",
        "Start from a template with its own preview. Creating a workspace never overwrites existing workspaces.",
        vec![content],
    )]
}

fn template_gallery<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Element<'a, AppMessage> {
    let columns = template_gallery_columns(content_width).max(1);
    let gap = TEMPLATE_GALLERY_GAP;
    let preview_width = ((content_width - gap * (columns as f32 - 1.0)) / columns as f32
        - TEMPLATE_GALLERY_CARD_PADDING * 2.0)
        .max(64.0);
    let selected_template = ctx.state.template_gallery.selected_template;
    let mut grid = column![].spacing(gap).width(Length::Fill);

    for row_specs in WORKSPACE_TEMPLATE_CATALOG.chunks(columns) {
        let mut grid_row = row![]
            .spacing(gap)
            .width(Length::Fill)
            .align_y(Alignment::Start);
        for spec in row_specs {
            let is_selected = selected_template == Some(spec.template);
            grid_row = grid_row.push(template_card(*spec, is_selected, preview_width));
        }
        for _ in row_specs.len()..columns {
            grid_row = grid_row.push(iced::widget::Space::new().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn template_card<'a>(
    spec: TemplateCardSpec,
    is_selected: bool,
    preview_width: f32,
) -> Element<'a, AppMessage> {
    let preview = workspace_preview::view(
        spec.preview_node(),
        preview_width,
        TEMPLATE_GALLERY_PREVIEW_HEIGHT,
        is_selected,
    );
    let badge_tone = if is_selected {
        style::controls::BadgeTone::Accent
    } else {
        style::controls::BadgeTone::Neutral
    };
    let header = row![
        text(spec.name)
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text)
            .wrapping(iced::widget::text::Wrapping::None),
        iced::widget::space::horizontal(),
        badge(spec.pane_label(), badge_tone),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let content = column![
        preview,
        header,
        text(spec.description)
            .size(text_size::SMALL)
            .style(style::secondary_text)
            .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(8)
    .width(Length::Fill);

    button(content)
        .width(Length::Fill)
        .padding(TEMPLATE_GALLERY_CARD_PADDING)
        .style(move |theme: &Theme, status| {
            style::controls::template_gallery_card(theme, status, is_selected)
        })
        .on_press(AppMessage::SettingsPage(Message::SelectTemplate(
            spec.template,
        )))
        .into()
}

fn template_creation_area<'a>(ctx: &SettingsPageContext<'a>) -> Element<'a, AppMessage> {
    let Some(spec) = ctx.state.template_gallery.selected_spec() else {
        return container(
            text("Select a template above to configure a new workspace.")
                .size(text_size::SMALL)
                .style(style::secondary_text),
        )
        .width(Length::Fill)
        .padding(12.0)
        .style(item_card)
        .into();
    };
    template_creation_panel(ctx, spec)
}

fn template_creation_panel<'a>(
    ctx: &SettingsPageContext<'a>,
    spec: TemplateCardSpec,
) -> Element<'a, AppMessage> {
    let state: &'a SettingsPageState = ctx.state;
    let gallery = &state.template_gallery;
    let tickers_table: &'a TickersTable = ctx.tickers_table;
    let market = gallery.effective_market(ctx.active_workspace_market);
    let name_value: &'a str = &gallery.name;
    let field_label = |label: &'static str| -> Element<'a, AppMessage> {
        text(label)
            .size(text_size::SMALL)
            .font(style::UI_FONT_MEDIUM)
            .style(style::secondary_text)
            .into()
    };

    let template_row = row![
        text("Template")
            .size(text_size::SMALL)
            .font(style::UI_FONT_MEDIUM)
            .style(style::secondary_text),
        iced::widget::space::horizontal(),
        text(spec.name)
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        badge(spec.pane_label(), style::controls::BadgeTone::Accent),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let name_input = text_input("Workspace name", name_value)
        .on_input(|value| AppMessage::SettingsPage(Message::TemplateNameChanged(value)))
        .padding(padding::top(6.0).bottom(6.0).left(10.0).right(10.0))
        .style(style::controls::text_input)
        .width(Length::Fill);

    let market_control = row![
        text(format_market_label(market))
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM)
            .style(style::title_text),
        iced::widget::space::horizontal(),
        standard_button(
            if gallery.market_picker_open {
                "Close market picker"
            } else {
                "Change market"
            },
            Some(style::icons::UiIcon::Globe),
            Some(AppMessage::SettingsPage(
                Message::ToggleTemplateMarketPicker
            )),
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let create_message = AppMessage::Layouts(modal::layout_manager::Message::CreateFromTemplate {
        template: spec.template,
        name: gallery.name.trim().to_string(),
        market: Some(market),
    });

    let mut panel = column![
        template_row,
        rule::horizontal(1.0).style(divider_rule),
        column![field_label("Workspace name"), name_input].spacing(4),
        column![field_label("Primary market"), market_control].spacing(4),
    ]
    .spacing(10)
    .width(Length::Fill);

    if gallery.market_picker_open {
        let picker = gallery
            .market_panel
            .view(tickers_table, None, None)
            .map(|message| AppMessage::SettingsPage(Message::TemplateMarketPicker(message)));
        panel = panel.push(
            container(picker)
                .width(Length::Fill)
                .height(Length::Fixed(TEMPLATE_MARKET_PICKER_HEIGHT))
                .clip(true),
        );
    }

    panel = panel.push(
        row![
            iced::widget::space::horizontal(),
            primary_button(
                "Create workspace",
                Some(style::icons::UiIcon::Plus),
                Some(create_message),
            ),
        ]
        .width(Length::Fill)
        .align_y(Alignment::Center),
    );

    container(panel)
        .width(Length::Fill)
        .padding(14.0)
        .style(item_card)
        .into()
}

fn format_market_label(info: TickerInfo) -> String {
    let (symbol, market_kind) = info.ticker.display_symbol_and_type();
    format!(
        "{symbol} {} · {}",
        crate::screen::shell::format_market_tag(market_kind),
        info.ticker.exchange.venue()
    )
}

fn market_data_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let size_unit_active = matches!(ctx.volume_size_unit, SizeUnit::Quote);
    let size_unit_toggle: Element<'a, AppMessage> = toggler(size_unit_active)
        .on_toggle(|checked| {
            let target = if checked {
                SizeUnit::Quote
            } else {
                SizeUnit::Base
            };
            let dialog = crate::screen::ConfirmDialog::new(
                "Changing the size display currency requires an application restart.".to_string(),
                Box::new(AppMessage::ApplyVolumeSizeUnit(target)),
            )
            .with_confirm_btn_text("Restart now".to_string());
            AppMessage::ToggleDialogModal(Some(dialog))
        })
        .style(style::controls::toggler)
        .into();
    let size_unit_control: Element<'a, AppMessage> = row![
        badge("Requires restart", style::controls::BadgeTone::Highlight),
        size_unit_toggle,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into();

    let cache_toggle: Element<'a, AppMessage> = toggler(ctx.cache_enabled)
        .on_toggle(AppMessage::SetMetadataCaching)
        .style(style::controls::toggler)
        .into();
    let refresh_label = if ctx.metadata_loading {
        "Refreshing…"
    } else {
        "Refresh Now"
    };
    let refresh = standard_button(
        refresh_label,
        Some(style::icons::UiIcon::Refresh),
        (!ctx.metadata_loading).then_some(AppMessage::RefreshMetadata),
    );
    let last_updated = if ctx.metadata_loading {
        "Refreshing metadata now…".to_string()
    } else {
        match ctx.metadata_last_update {
            Some(at) => format!("Last updated {}", data::util::relative_time_label(at)),
            None => "Metadata not fetched yet".to_string(),
        }
    };
    let network_editor = ctx
        .network_editor
        .view_embedded(ctx.network_config, ctx.network_restart_pending)
        .map(AppMessage::NetworkEditor);

    vec![
        section_card(
            "Display & Metadata",
            "Global display units and ticker metadata cache behavior.",
            vec![
                setting_row(
                    "Size in quote currency",
                    "Display sizes and volumes in quote currency (USD). Has no effect on inverse perpetuals or open interest.",
                    size_unit_control,
                ),
                setting_row(
                    "Cache ticker metadata",
                    "Store ticker metadata on disk between sessions to speed up startup.",
                    cache_toggle,
                ),
                setting_row("Metadata refresh", last_updated, refresh),
            ],
        ),
        section_card(
            "Network, Proxy, Trade Fetch & QuantWheel",
            "Saved proxy, market-data server, trade fetch mode, and QuantWheel sign-in. Network changes take effect after restart.",
            vec![network_editor],
        ),
    ]
}

fn charts_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_market_data = standard_button(
        "Open Market Data & Connections",
        Some(style::icons::UiIcon::Globe),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::MarketDataConnections,
        ))),
    );
    let open_layouts = standard_button(
        "Open Workspaces & Layouts",
        Some(style::icons::UiIcon::Grid),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::WorkspacesLayouts,
        ))),
    );
    let open_add_view = standard_button(
        "Open Add View",
        Some(style::icons::UiIcon::Plus),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::AddView),
        ))),
    );

    vec![
        section_card(
            "Global defaults",
            "Chart panes share a few global settings. Everything else is configured inside the pane that uses it.",
            vec![
                setting_row(
                    "Size unit",
                    "Charts, heatmaps, footprint, and Time & Sales use the Size in quote currency setting.",
                    open_market_data,
                ),
                setting_row(
                    "Workspace presets",
                    "Starter presets include chart, footprint, heatmap, ladder, tape, GEX, and News panes.",
                    open_layouts,
                ),
                setting_row(
                    "Active workspace",
                    "Panes in the active dashboard.",
                    value_text(format!(
                        "{} · {} panes",
                        ctx.active_layout_name, ctx.pane_count
                    )),
                ),
            ],
        ),
        section_card(
            "Per-pane configuration",
            "Candlestick, footprint, heatmap, ladder, Time & Sales, GEX, and News options live in each pane's Settings modal. Open a pane's Settings from its header, or use Add view to add or replace a pane.",
            vec![setting_row(
                "Add view",
                "Open the view picker to add or replace a pane.",
                open_add_view,
            )],
        ),
    ]
}

fn indicators_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_market_data = standard_button(
        "Open Market Data & Connections",
        Some(style::icons::UiIcon::Globe),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::MarketDataConnections,
        ))),
    );
    let open_palette = standard_button(
        "Open Command Palette",
        Some(style::icons::UiIcon::Search),
        Some(AppMessage::CommandPalette(
            crate::modal::command_palette::Message::Toggle,
        )),
    );

    vec![
        section_card(
            "Global analytics connections",
            "QuantWheel authentication for GEX analytics is configured in Market Data & Connections.",
            vec![setting_row(
                "QuantWheel",
                "Sign in to QuantWheel to unlock GEX analytics results beyond anonymous access.",
                open_market_data,
            )],
        ),
        section_card(
            "Per-pane indicators & analytics",
            "Indicators, GEX levels, GEX overlays, heatmap indicators, and study parameters live in each pane's Indicators modal. There are no global indicator defaults in this build.",
            vec![
                setting_row(
                    "Active workspace",
                    "Panes in the active dashboard.",
                    value_text(format!(
                        "{} · {} panes",
                        ctx.active_layout_name, ctx.pane_count
                    )),
                ),
                setting_row(
                    "Indicators",
                    "Open the Command Palette to run indicator and pane commands.",
                    open_palette,
                ),
            ],
        ),
    ]
}

fn audio_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let audio_controls = ctx
        .audio_stream
        .view_embedded(ctx.active_streams.clone())
        .map(AppMessage::AudioStream);
    vec![section_card(
        "Playback & Stream Alerts",
        "Control output volume and choose which trade streams trigger sounds. Thresholds are stored per stream.",
        vec![audio_controls],
    )]
}

fn storage_sections<'a>() -> Vec<Element<'a, AppMessage>> {
    let open_folder = standard_button(
        "Open Data Folder",
        Some(style::icons::UiIcon::Folder),
        Some(AppMessage::DataFolderRequested),
    );
    let invalidate = danger_button(
        "Invalidate Market-Data Cache",
        Some(style::icons::UiIcon::Trash),
        AppMessage::ToggleDialogModal(Some(
            crate::screen::ConfirmDialog::new(
                "This deletes all cached market data and restarts indicator analysis. Continue?"
                    .to_string(),
                Box::new(AppMessage::InvalidateMarketDataCache),
            )
            .with_confirm_btn_text("Invalidate cache".to_string()),
        )),
    );

    vec![section_card(
        "Local storage",
        "Manage local application data and cached market history.",
        vec![
            setting_row(
                "Data folder",
                "Open the folder that stores configuration and cached data.",
                open_folder,
            ),
            setting_row(
                "Market-data cache",
                "Delete cached klines, trades, open interest, and bubble summaries, then fetch them again.",
                invalidate,
            ),
        ],
    )]
}

fn diagnostics_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let debug_toggle: Element<'a, AppMessage> = toggler(ctx.debug_terminal_enabled)
        .on_toggle(AppMessage::ToggleDebugTerminal)
        .style(style::controls::toggler)
        .into();
    let (phase_label, phase_tone) = match ctx.connectivity_phase {
        ConnectivityPhase::Online => ("Online", style::controls::BadgeTone::Positive),
        ConnectivityPhase::Connecting => ("Connecting", style::controls::BadgeTone::Highlight),
        ConnectivityPhase::Offline => ("Offline", style::controls::BadgeTone::Negative),
    };
    let phase_badge: Element<'a, AppMessage> = badge(phase_label, phase_tone);
    let streams = value_text(format!(
        "{}/{} connected",
        ctx.connected_streams, ctx.expected_streams
    ));
    let offline_reason = ctx
        .offline_reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("None")
        .to_string();
    let open_folder = standard_button(
        "Open Data Folder",
        Some(style::icons::UiIcon::Folder),
        Some(AppMessage::DataFolderRequested),
    );

    vec![section_card(
        "Runtime diagnostics",
        "Inspect connectivity health and enable detailed logging.",
        vec![
            setting_row(
                "Debug terminal",
                "Show the live application log terminal.",
                debug_toggle,
            ),
            setting_row(
                "Connection phase",
                "Current aggregate market-data connection state.",
                phase_badge,
            ),
            setting_row(
                "Streams",
                "Connected market-data streams out of expected streams.",
                streams,
            ),
            setting_row(
                "Offline reason",
                "Last reported reason for a disconnected stream.",
                value_text(offline_reason),
            ),
            setting_row(
                "Data folder",
                "Open logs, configuration, and cache files.",
                open_folder,
            ),
        ],
    )]
}

fn build_commit_element<'a>() -> Element<'a, AppMessage> {
    let (_, commit_label) = version::app_build_version_parts();
    match (commit_label, version::build_commit_url()) {
        (Some(label), Some(url)) => {
            button(text(label).size(text_size::SMALL).font(style::AZERET_MONO))
                .padding(0)
                .style(style::button::text_link_secondary)
                .on_press(AppMessage::OpenUrlRequested(Cow::Owned(url)))
                .into()
        }
        _ => value_text("Release build"),
    }
}

fn about_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let (version_label, _) = version::app_build_version_parts();
    let github: Element<'a, AppMessage> = button(
        text("GitHub repository")
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM),
    )
    .padding(0)
    .style(style::button::text_link)
    .on_press(AppMessage::OpenUrlRequested(Cow::Borrowed(
        version::GITHUB_REPOSITORY_URL,
    )))
    .into();
    let commit: Element<'a, AppMessage> = build_commit_element();

    let update_state = ctx.update_state;
    let checking = matches!(update_state.status, UpdateCheckStatus::Checking);
    let automatic_toggle: Element<'a, AppMessage> = toggler(update_state.automatic_checks)
        .on_toggle(AppMessage::SetAutomaticUpdateChecks)
        .style(style::controls::toggler)
        .into();
    let check_button = standard_button(
        if checking {
            "Checking…"
        } else {
            "Check for updates"
        },
        Some(style::icons::UiIcon::Refresh),
        (!checking).then_some(AppMessage::CheckForUpdatesManual),
    );
    let last_checked = match update_state.last_checked_at {
        Some(at) => format!(
            "{} UTC · {}",
            at.format("%Y-%m-%d %H:%M"),
            data::util::relative_time_label(at)
        ),
        None => "Never".to_string(),
    };
    let latest_known = update_state
        .latest_known_version()
        .unwrap_or("--")
        .to_string();
    let channel = update_state.installed.channel().label();
    let installed_version = update_state.installed.display_version();
    let mut update_rows: Vec<Element<'a, AppMessage>> = vec![
        setting_row(
            "Installed version",
            "Version and build channel of this installation.",
            value_text(installed_version),
        ),
        setting_row(
            "Build commit",
            "Source commit for this build.",
            build_commit_element(),
        ),
        setting_row(
            "Release channel",
            "Release channel used to compare versions.",
            value_text(channel),
        ),
        setting_row(
            "Latest available version",
            "Newest version reported by the last update check.",
            value_text(latest_known),
        ),
        setting_row(
            "Last update check",
            "Time of the most recent update check in UTC.",
            value_text(last_checked),
        ),
        setting_row(
            "Update status",
            "Result of the most recent update check.",
            value_text(update_state.status_summary()),
        ),
        setting_row(
            "Automatic update checks",
            "Check for new releases in the background at startup and periodically.",
            automatic_toggle,
        ),
        setting_row(
            "Manual check",
            "Check GitHub for updates now without waiting for the next scheduled check.",
            check_button,
        ),
    ];

    if let UpdateCheckStatus::Checked(UpdateOutcome::UpdateAvailable(info)) = &update_state.status {
        let view_release = standard_button(
            "View release",
            Some(style::icons::UiIcon::ExternalLink),
            Some(AppMessage::OpenUrlRequested(Cow::Owned(
                info.release_url.clone(),
            ))),
        );
        let mut actions = row![view_release].spacing(8).align_y(Alignment::Center);
        if info.availability == ReleaseAvailability::DownloadableRelease
            && let Some(url) = info.download_url.as_ref()
        {
            actions = actions.push(standard_button(
                "Download",
                Some(style::icons::UiIcon::Download),
                Some(AppMessage::OpenUrlRequested(Cow::Owned(url.clone()))),
            ));
        }
        let availability_detail = match info.availability {
            ReleaseAvailability::DownloadableRelease => {
                "A binary release for this platform is available."
            }
            ReleaseAvailability::ReleaseWithoutBinary => {
                "The release has no binary for this platform."
            }
            ReleaseAvailability::SourceTagOnly => "Source tag only · no binary release.",
        };
        update_rows.push(
            container(
                row![
                    column![
                        text(format!("Update available: {}", info.available_version))
                            .size(text_size::BODY)
                            .font(style::UI_FONT_MEDIUM)
                            .style(style::title_text),
                        text(availability_detail)
                            .size(text_size::SMALL)
                            .style(style::secondary_text)
                            .wrapping(iced::widget::text::Wrapping::Word),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    actions,
                ]
                .spacing(16)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .into(),
        );
    }

    vec![
        section_card(
            "Flowdepth",
            "Desktop market analysis workspace.",
            vec![
                setting_row(
                    "Version",
                    "Application build version.",
                    value_text(version_label),
                ),
                setting_row("Commit", "Source commit for this build.", commit),
                setting_row(
                    "GitHub",
                    "Source code, releases, and issue tracker.",
                    github,
                ),
            ],
        ),
        section_card(
            "Updates",
            "Installed version, release channel, and background update checks.",
            update_rows,
        ),
        section_card(
            "License & attribution",
            "Open-source license and technology credits.",
            vec![
                setting_row(
                    "License",
                    "Flowdepth is free software licensed under the GNU General Public License v3.0 or later.",
                    value_text("GPL-3.0-or-later"),
                ),
                setting_row(
                    "Attribution",
                    "Built with Rust and iced. Market data comes from the configured exchange and options providers.",
                    value_text("Rust · iced"),
                ),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::dashboard::Dashboard;
    use exchange::{Ticker, adapter::Exchange};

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

    fn test_tickers_table() -> TickersTable {
        let (table, _task) = TickersTable::new(test_handles(), data::MarketMetadata::default());
        table
    }

    fn test_workspace(
        full_workspace: bool,
    ) -> (
        crate::app::state::WorkspaceState,
        exchange::adapter::AdapterHandles,
    ) {
        let handles = test_handles();
        let (tickers_table, _task) =
            TickersTable::new(handles.clone(), data::MarketMetadata::default());
        let mut layout_manager = LayoutManager::new();
        if full_workspace {
            let id = layout_manager.layouts[0].id.unique;
            layout_manager.layouts[0].id.name = "Existing Workspace".to_string();
            layout_manager.layouts[0].market =
                Some(crate::layout::presets::default_ticker().ticker);
            layout_manager.layouts[0].dashboard = crate::layout::dashboard_from_data(
                WorkspacePreset::FullWorkspace.build_dashboard(None),
                id,
            );
        }
        (
            crate::app::state::WorkspaceState {
                layout_manager,
                sidebar: crate::screen::dashboard::Sidebar {
                    state: data::Sidebar::default(),
                    tickers_table,
                },
                save_state_enabled: false,
                theme: data::Theme::default(),
                favorite_drawing_tools: Vec::new(),
                auto_save_workspaces: true,
                restore_last_workspace: true,
            },
            handles,
        )
    }

    fn test_window_state() -> crate::app::state::WindowState {
        crate::app::state::WindowState {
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

    fn collect_workspace_stream_tickers(pane: &data::Pane, out: &mut Vec<Ticker>) {
        use data::layout::pane::MarketSource;
        match pane {
            data::Pane::Split { a, b, .. } => {
                collect_workspace_stream_tickers(a, out);
                collect_workspace_stream_tickers(b, out);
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
            } => {
                if settings.market_source == MarketSource::Workspace {
                    for stream in stream_type {
                        match stream {
                            data::stream::PersistStreamKind::Kline { ticker, .. }
                            | data::stream::PersistStreamKind::Trades { ticker } => {
                                out.push(*ticker);
                            }
                            data::stream::PersistStreamKind::Depth(depth)
                            | data::stream::PersistStreamKind::DepthAndTrades(depth) => {
                                out.push(depth.ticker);
                            }
                        }
                    }
                }
            }
            data::Pane::GexChart {
                liquidity_reference,
                settings,
                ..
            } => {
                if settings.market_source == MarketSource::Workspace
                    && let Some(info) = liquidity_reference
                {
                    out.push(info.ticker);
                }
            }
            data::Pane::NewsTracker { .. } | data::Pane::Starter { .. } => {}
        }
    }

    #[test]
    fn category_search_filters_by_title_subtitle_and_setting_names() {
        assert_eq!(filtered_categories("").len(), SettingsCategory::ALL.len());
        assert!(filtered_categories("cache").contains(&SettingsCategory::StorageCache));
        assert!(filtered_categories("debug terminal").contains(&SettingsCategory::Diagnostics));
        assert!(filtered_categories("theme").contains(&SettingsCategory::Appearance));
        assert!(filtered_categories("github").contains(&SettingsCategory::About));
        assert!(filtered_categories("updates").contains(&SettingsCategory::About));
        assert!(filtered_categories("sidebar position").contains(&SettingsCategory::General));
        assert!(filtered_categories("impossible-keyword-xyz").is_empty());

        let mut state = SettingsPageState::default();
        state.update(Message::SearchChanged("network".to_string()));
        assert!(
            state
                .filtered_categories()
                .contains(&SettingsCategory::MarketDataConnections)
        );
        state.update(Message::SelectCategory(SettingsCategory::About));
        assert_eq!(state.category, SettingsCategory::About);
        state.update(Message::Open(None));
        assert!(state.open);
        assert_eq!(state.category, SettingsCategory::About);
        assert!(state.search_query.is_empty());
    }

    #[test]
    fn sidebar_menus_route_to_settings_categories() {
        assert_eq!(
            SettingsCategory::from_sidebar_menu(sidebar_config::Menu::Network),
            Some(SettingsCategory::MarketDataConnections)
        );
        assert_eq!(
            SettingsCategory::from_sidebar_menu(sidebar_config::Menu::Settings),
            None
        );
        assert_eq!(
            SettingsCategory::from_sidebar_menu(sidebar_config::Menu::Audio),
            Some(SettingsCategory::AudioNotifications)
        );
        assert_eq!(
            SettingsCategory::from_sidebar_menu(sidebar_config::Menu::Layout),
            None
        );
    }

    #[test]
    fn opening_and_closing_preserves_dashboard_and_saved_state() {
        let layout_id = uuid::Uuid::new_v4();
        let dashboard = Dashboard::empty(layout_id);
        let pane_count = dashboard.panes.len();
        let saved = data::State::from_parts(
            data::Layouts {
                layouts: Vec::new(),
                active_layout: Some("Workspace".to_string()),
            },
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
        );
        let saved_before = serde_json::to_value(&saved).expect("serialize saved state");
        let saved_text = serde_json::to_string(&saved).expect("serialize saved state text");
        assert!(!saved_text.to_ascii_lowercase().contains("settings_page"));
        assert!(!saved_text.to_ascii_lowercase().contains("settingspage"));

        let mut page = SettingsPageState::default();
        page.update(Message::Open(Some(SettingsCategory::StorageCache)));
        assert!(page.open);
        assert_eq!(page.category, SettingsCategory::StorageCache);
        page.update(Message::Close);
        assert!(!page.open);
        assert_eq!(page.category, SettingsCategory::StorageCache);

        assert_eq!(dashboard.layout_id(), layout_id);
        assert_eq!(dashboard.panes.len(), pane_count);
        let saved_after = serde_json::to_value(&saved).expect("serialize saved state");
        assert_eq!(saved_before, saved_after);
    }

    #[test]
    fn theme_gallery_columns_switch_at_expected_widths() {
        assert_eq!(theme_gallery_columns(660.0), 3);
        assert_eq!(theme_gallery_columns(659.9), 2);
        assert_eq!(theme_gallery_columns(420.0), 2);
        assert_eq!(theme_gallery_columns(419.9), 1);
        assert_eq!(theme_gallery_columns(1200.0), 3);
        assert_eq!(theme_gallery_columns(0.0), 1);
    }

    #[test]
    fn theme_gallery_columns_for_window_account_for_settings_chrome() {
        assert_eq!(theme_gallery_columns_for_window(1920.0), 3);
        assert_eq!(theme_gallery_columns_for_window(1057.0), 3);
        assert_eq!(theme_gallery_columns_for_window(1056.0), 2);
        assert_eq!(theme_gallery_columns_for_window(817.0), 2);
        assert_eq!(theme_gallery_columns_for_window(816.0), 1);
        assert_eq!(theme_gallery_columns_for_window(4000.0), 3);
    }

    #[test]
    fn theme_preview_swatches_match_semantic_tokens() {
        let themes = [
            (
                "FlowDepth Obsidian",
                Theme::Custom(data::config::theme::default_theme().into()),
            ),
            (
                "Flowsurface Classic",
                Theme::Custom(data::config::theme::legacy_flowsurface_theme().into()),
            ),
            ("Light", Theme::Light),
        ];

        for (label, theme) in themes {
            let tokens = UiTokens::from_theme(&theme);
            assert_eq!(
                theme_preview_swatches(&theme),
                [
                    tokens.app_bg,
                    tokens.panel_bg,
                    tokens.elevated_bg,
                    tokens.text_primary,
                    tokens.accent,
                    tokens.positive,
                    tokens.negative,
                    tokens.highlight,
                ],
                "{label}: preview swatches must follow UiTokens"
            );
        }
    }

    #[test]
    fn theme_gallery_matches_each_active_theme_once_and_drops_legacy_search_terms() {
        let themes = predefined_themes();
        assert_eq!(themes.len(), 24);
        for current_theme in &themes {
            let card_count = themes
                .iter()
                .filter(|theme| *theme == current_theme)
                .count();
            assert_eq!(
                card_count, 1,
                "theme {current_theme} must match exactly one gallery card"
            );
        }

        for query in ["theme editor", "custom palette"] {
            assert!(
                !SettingsCategory::Appearance.matches_query(query),
                "query {query:?} must not match Appearance"
            );
            assert!(
                !filtered_categories(query).contains(&SettingsCategory::Appearance),
                "query {query:?} must not list Appearance"
            );
        }

        let color = data::config::theme::hex_to_color(data::config::theme::OBSIDIAN_ACCENT)
            .expect("accent color parses");
        let hsva = data::config::theme::to_hsva(color);
        let roundtrip = data::config::theme::from_hsva(hsva);
        assert_eq!(roundtrip.a, color.a);
        let _: iced::Element<'_, ()> = crate::widget::color_picker::color_picker(hsva, |_| ());
    }

    #[test]
    fn move_gallery_focus_follows_grid_navigation_rules() {
        assert_eq!(
            move_gallery_focus(None, 4, 24, 3, GalleryNavAction::Right),
            4
        );
        assert_eq!(
            move_gallery_focus(None, 4, 24, 3, GalleryNavAction::Next),
            0
        );
        assert_eq!(
            move_gallery_focus(None, 4, 24, 3, GalleryNavAction::Prev),
            23
        );
        assert_eq!(
            move_gallery_focus(Some(0), 0, 24, 3, GalleryNavAction::Left),
            0
        );
        assert_eq!(
            move_gallery_focus(Some(23), 0, 24, 3, GalleryNavAction::Right),
            23
        );
        assert_eq!(
            move_gallery_focus(Some(4), 0, 24, 3, GalleryNavAction::Up),
            1
        );
        assert_eq!(
            move_gallery_focus(Some(22), 0, 24, 3, GalleryNavAction::Down),
            23
        );
        assert_eq!(
            move_gallery_focus(Some(23), 0, 24, 3, GalleryNavAction::Next),
            0
        );
        assert_eq!(
            move_gallery_focus(Some(0), 0, 24, 3, GalleryNavAction::Prev),
            23
        );
        assert_eq!(
            move_gallery_focus(Some(10), 0, 24, 3, GalleryNavAction::First),
            0
        );
        assert_eq!(
            move_gallery_focus(Some(10), 0, 24, 2, GalleryNavAction::Last),
            23
        );
        assert_eq!(
            move_gallery_focus(Some(10), 0, 24, 1, GalleryNavAction::Down),
            11
        );
        assert_eq!(
            move_gallery_focus(None, 0, 0, 3, GalleryNavAction::Right),
            0
        );
    }

    #[test]
    fn theme_gallery_focus_state_navigates_and_clears() {
        let mut state = SettingsPageState::default();
        state.update(Message::SelectCategory(SettingsCategory::Appearance));
        state.update(Message::NavigateThemes {
            action: GalleryNavAction::Right,
            columns: 3,
            active_index: 2,
        });
        assert_eq!(state.focused_theme_index, Some(2));
        state.update(Message::NavigateThemes {
            action: GalleryNavAction::Down,
            columns: 3,
            active_index: 2,
        });
        assert_eq!(state.focused_theme_index, Some(5));
        state.update(Message::ClearThemeFocus);
        assert_eq!(state.focused_theme_index, None);
        state.update(Message::NavigateThemes {
            action: GalleryNavAction::Next,
            columns: 3,
            active_index: 2,
        });
        assert_eq!(state.focused_theme_index, Some(0));
        state.update(Message::NavigateThemes {
            action: GalleryNavAction::Last,
            columns: 3,
            active_index: 0,
        });
        assert_eq!(
            state.focused_theme_index,
            Some(predefined_themes().len() - 1)
        );
        state.update(Message::Close);
        assert_eq!(state.focused_theme_index, None);
        state.update(Message::Open(Some(SettingsCategory::Appearance)));
        state.update(Message::NavigateThemes {
            action: GalleryNavAction::Last,
            columns: 3,
            active_index: 0,
        });
        assert_eq!(
            state.focused_theme_index,
            Some(predefined_themes().len() - 1)
        );
        state.update(Message::SelectCategory(SettingsCategory::General));
        assert_eq!(state.focused_theme_index, None);
    }

    #[test]
    fn theme_selection_preserves_settings_page_panes_and_streams() {
        let handles = exchange::adapter::AdapterHandles::spawn_venues(
            &reqwest::Client::new(),
            std::iter::empty::<exchange::adapter::Venue>(),
            None,
        );
        let (tickers_table, _task) = crate::screen::dashboard::tickers_table::TickersTable::new(
            handles,
            data::MarketMetadata::default(),
        );
        let mut layout_manager = LayoutManager::new();
        let second_id = uuid::Uuid::new_v4();
        let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
        layout_manager.insert_layout(
            crate::layout::LayoutId {
                unique: second_id,
                name: "Second".to_string(),
            },
            crate::layout::dashboard_from_data(data_dashboard, second_id),
        );

        let mut workspace = crate::app::state::WorkspaceState {
            layout_manager,
            sidebar: crate::screen::dashboard::Sidebar {
                state: data::Sidebar::default(),
                tickers_table,
            },
            save_state_enabled: false,
            theme: data::Theme::default(),
            favorite_drawing_tools: Vec::new(),
            auto_save_workspaces: true,
            restore_last_workspace: true,
        };

        let snapshot = |workspace: &crate::app::state::WorkspaceState| {
            workspace
                .layout_manager
                .layouts
                .iter()
                .map(|layout| {
                    let dashboard = &layout.dashboard;
                    (
                        layout.id.unique,
                        layout.id.name.clone(),
                        dashboard.panes.iter().count(),
                        dashboard.streams.depth_streams(None).len(),
                        dashboard.streams.kline_streams(None).len(),
                        dashboard.streams.combined_used().count(),
                    )
                })
                .collect::<Vec<_>>()
        };

        let before = snapshot(&workspace);
        assert!(before.iter().any(|(_, _, panes, depth, kline, streams)| {
            *panes > 1 && (*depth > 0 || *kline > 0 || *streams > 0)
        }));

        let theme = predefined_themes()
            .into_iter()
            .find(|theme| theme.to_string() == "Light")
            .expect("Light is a predefined theme");

        let _ = crate::app::layout_window::handle_theme_selected(
            &mut workspace,
            crate::window::Id::unique(),
            theme.clone(),
        );

        assert_eq!(workspace.theme.0, theme);
        assert_eq!(snapshot(&workspace), before);
    }

    #[test]
    fn action_button_styles_share_geometry_across_themes_and_statuses() {
        use iced::widget::button;

        let themes = [
            (
                "FlowDepth Obsidian",
                Theme::Custom(data::config::theme::default_theme().into()),
            ),
            ("Light", Theme::Light),
        ];
        let statuses = [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
            button::Status::Disabled,
        ];
        for (label, theme) in &themes {
            for status in statuses {
                let standard = style::controls::standard_button(theme, status);
                let primary = style::controls::primary_button(theme, status);
                let danger = style::controls::danger_button(theme, status);
                assert_eq!(standard.border.width, 1.0, "{label} {status:?} standard");
                assert_eq!(
                    standard.border.radius,
                    style::radius::MD.into(),
                    "{label} {status:?} standard"
                );
                for (tone, style) in [("primary", primary), ("danger", danger)] {
                    assert_eq!(
                        style.border.width, standard.border.width,
                        "{label} {status:?} {tone}"
                    );
                    assert_eq!(
                        style.border.radius, standard.border.radius,
                        "{label} {status:?} {tone}"
                    );
                }
            }
        }
    }

    fn assert_settings_page_renders_for_update_state(update_state: &crate::update::UpdateState) {
        let mut state = SettingsPageState::default();
        state.update(Message::SelectCategory(SettingsCategory::About));
        let theme = Theme::Custom(data::config::theme::default_theme().into());
        let network = data::Network::default();
        let network_editor = NetworkEditor::new(&network);
        let (audio_stream, _) = AudioStream::new(data::AudioStream::default());
        let layout_manager = LayoutManager::new();
        let tickers_table = test_tickers_table();
        let _element: Element<'_, AppMessage> = view(SettingsPageContext {
            state: &state,
            current_theme: &theme,
            network_editor: &network_editor,
            network_config: &network,
            audio_stream: &audio_stream,
            layout_manager: &layout_manager,
            tickers_table: &tickers_table,
            active_workspace_market: None,
            timezone: data::UserTimezone::default(),
            ui_scale_factor: data::ScaleFactor::default(),
            sidebar_position: sidebar_config::Position::Left,
            volume_size_unit: SizeUnit::Base,
            cache_enabled: false,
            metadata_loading: false,
            metadata_last_update: None,
            debug_terminal_enabled: false,
            connectivity_phase: ConnectivityPhase::Online,
            connected_streams: 0,
            expected_streams: 0,
            offline_reason: None,
            active_layout_name: "Default",
            layout_count: 1,
            pane_count: 1,
            auto_save_workspaces: true,
            restore_last_workspace: true,
            network_restart_pending: false,
            active_streams: Vec::new(),
            update_state,
        });
    }

    #[test]
    fn settings_page_view_constructs_for_multiple_update_states() {
        assert_settings_page_renders_for_update_state(&crate::update::UpdateState::new(true, None));

        let installed = crate::update::InstalledBuild {
            app_version: "0.8.10".to_string(),
            git_sha: Some("abcdef1234567890".to_string()),
            git_branch: Some("develop".to_string()),
            is_release_tag: false,
            is_official_release: false,
        };
        let downloadable = crate::update::AvailableUpdate {
            installed_version: "v0.8.10-dev".to_string(),
            available_version: "v0.9.0".to_string(),
            tag_name: "v0.9.0".to_string(),
            channel: crate::update::ReleaseChannel::Stable,
            release_url: "https://github.com/Niketion/flowdepth/releases/tag/v0.9.0".to_string(),
            download_url: Some(
                "https://github.com/Niketion/flowdepth/releases/download/v0.9.0/app.zip"
                    .to_string(),
            ),
            asset_name: Some("app.zip".to_string()),
            availability: crate::update::ReleaseAvailability::DownloadableRelease,
            published_at: None,
        };
        let source_only = crate::update::AvailableUpdate {
            download_url: None,
            asset_name: None,
            availability: crate::update::ReleaseAvailability::SourceTagOnly,
            ..downloadable.clone()
        };
        let statuses = [
            crate::update::UpdateCheckStatus::Idle,
            crate::update::UpdateCheckStatus::Checking,
            crate::update::UpdateCheckStatus::Checked(crate::update::UpdateOutcome::UpToDate {
                latest_version: "v0.8.10".to_string(),
                channel: crate::update::ReleaseChannel::Stable,
                release_url: None,
            }),
            crate::update::UpdateCheckStatus::Checked(
                crate::update::UpdateOutcome::UpdateAvailable(downloadable),
            ),
            crate::update::UpdateCheckStatus::Checked(
                crate::update::UpdateOutcome::UpdateAvailable(source_only),
            ),
            crate::update::UpdateCheckStatus::Checked(
                crate::update::UpdateOutcome::CannotCompare {
                    installed_version: "v0.8.10-dev".to_string(),
                    latest_version: Some("v0.9.0".to_string()),
                    channel: crate::update::ReleaseChannel::Stable,
                    release_url: None,
                    reason: "Test reason".to_string(),
                },
            ),
            crate::update::UpdateCheckStatus::Error(crate::update::UpdateCheckError::Offline(
                "offline".to_string(),
            )),
        ];
        for status in statuses {
            let mut update_state =
                crate::update::UpdateState::with_installed(installed.clone(), true, None);
            update_state.status = status;
            update_state.last_checked_at = chrono::DateTime::from_timestamp(1_735_689_600, 0);
            assert_settings_page_renders_for_update_state(&update_state);
        }
    }

    #[test]
    fn settings_page_view_constructs_for_every_category() {
        let mut state = SettingsPageState::default();
        let theme = Theme::Custom(data::config::theme::default_theme().into());
        let network = data::Network::default();
        let network_editor = NetworkEditor::new(&network);
        let (audio_stream, _) = AudioStream::new(data::AudioStream::default());
        let layout_manager = LayoutManager::new();
        let tickers_table = test_tickers_table();
        let update_state = crate::update::UpdateState::new(true, None);
        for category in SettingsCategory::ALL {
            state.update(Message::SelectCategory(category));
            assert_eq!(state.category, category);
            let _element: Element<'_, AppMessage> = view(SettingsPageContext {
                state: &state,
                current_theme: &theme,
                network_editor: &network_editor,
                network_config: &network,
                audio_stream: &audio_stream,
                layout_manager: &layout_manager,
                tickers_table: &tickers_table,
                active_workspace_market: None,
                timezone: data::UserTimezone::default(),
                ui_scale_factor: data::ScaleFactor::default(),
                sidebar_position: sidebar_config::Position::Left,
                volume_size_unit: SizeUnit::Base,
                cache_enabled: false,
                metadata_loading: false,
                metadata_last_update: None,
                debug_terminal_enabled: false,
                connectivity_phase: ConnectivityPhase::Online,
                connected_streams: 0,
                expected_streams: 0,
                offline_reason: None,
                active_layout_name: "Default",
                layout_count: 1,
                pane_count: 1,
                auto_save_workspaces: true,
                restore_last_workspace: true,
                network_restart_pending: false,
                active_streams: Vec::new(),
                update_state: &update_state,
            });
        }
    }

    #[test]
    fn workspace_template_catalog_matches_ids_descriptions_and_pane_counts() {
        let expected = [
            (
                WorkspaceTemplateId::FullWorkspace,
                "Full Workspace",
                8usize,
                "8 panels",
            ),
            (
                WorkspaceTemplateId::ScalpingOrderFlow,
                "Scalping Flow",
                5,
                "5 panels",
            ),
            (
                WorkspaceTemplateId::MarketStructure,
                "Market Structure",
                4,
                "4 panels",
            ),
            (
                WorkspaceTemplateId::OptionsIntelligence,
                "Options Intelligence",
                4,
                "4 panels",
            ),
            (WorkspaceTemplateId::Blank, "Blank Workspace", 1, "1 panel"),
        ];
        assert_eq!(WORKSPACE_TEMPLATE_CATALOG.len(), expected.len());
        for (spec, (template, name, panes, pane_label)) in
            WORKSPACE_TEMPLATE_CATALOG.into_iter().zip(expected)
        {
            assert_eq!(spec.template, template);
            assert_eq!(spec.name, name);
            assert!(!spec.description.is_empty());
            assert_eq!(spec.preview_node().pane_count(), panes, "{name}");
            assert_eq!(spec.pane_count(), panes, "{name}");
            assert_eq!(spec.pane_label(), pane_label, "{name}");
            if let Some(preset) = WorkspacePreset::from_template_id(template) {
                assert_eq!(spec.description, preset.summary());
            } else {
                assert_eq!(template, WorkspaceTemplateId::Blank);
                assert_eq!(
                    spec.description,
                    "Empty single-pane workspace ready to customize."
                );
            }
        }
        assert_eq!(template_gallery_columns(660.0), 3);
        assert_eq!(template_gallery_columns(659.9), 2);
        assert_eq!(template_gallery_columns(0.0), 2);
    }

    #[test]
    fn template_name_tracks_selection_and_market_until_manually_edited() {
        let eth = ticker_info("ETHUSDT");
        let btc = crate::layout::presets::default_ticker();
        let mut state = SettingsPageState::default();
        state.update_with_market(
            Message::SelectWorkspacesTab(WorkspacesTab::Templates),
            Some(eth),
        );
        state.update_with_market(
            Message::SelectTemplate(WorkspaceTemplateId::FullWorkspace),
            Some(eth),
        );
        assert_eq!(state.template_gallery.name, "Full Workspace - ETH");
        assert_eq!(state.template_gallery.effective_market(Some(eth)), eth);
        state.update_with_market(
            Message::TemplateMarketPicker(mini_tickers_list::Message::RowSelected(
                RowSelection::Switch(eth),
            )),
            Some(btc),
        );
        assert_eq!(state.template_gallery.market, Some(eth));
        state.update_with_market(
            Message::SelectTemplate(WorkspaceTemplateId::ScalpingOrderFlow),
            Some(btc),
        );
        assert_eq!(state.template_gallery.name, "Scalping Flow - ETH");
        assert_eq!(
            suggested_template_name(WorkspaceTemplateId::Blank, Some(eth)),
            "Blank Workspace - ETH"
        );
        assert_eq!(
            suggested_template_name(WorkspaceTemplateId::Blank, None),
            "Blank Workspace"
        );
        assert_eq!(TemplateGalleryState::default().effective_market(None), btc);
        state.update(Message::TemplateNameChanged("My Desk".to_string()));
        assert!(state.template_gallery.name_edited);
        state.update_with_market(
            Message::SelectTemplate(WorkspaceTemplateId::Blank),
            Some(btc),
        );
        assert_eq!(state.template_gallery.name, "My Desk");
        state.update_with_market(
            Message::TemplateMarketPicker(mini_tickers_list::Message::RowSelected(
                RowSelection::Switch(btc),
            )),
            Some(eth),
        );
        assert_eq!(state.template_gallery.name, "My Desk");
    }

    #[test]
    fn create_from_template_creates_independent_workspace_and_preserves_existing() {
        let (mut workspace, handles) = test_workspace(true);
        let window_state = test_window_state();
        let mut notifications = crate::notify::Notifications::new();
        let existing_layout = &workspace.layout_manager.layouts[0];
        let existing_id = existing_layout.id.unique;
        let existing_name = existing_layout.id.name.clone();
        let existing_market = existing_layout.market;
        let existing_panes = existing_layout.dashboard.panes.len();
        let existing_pane_ids: Vec<uuid::Uuid> = existing_layout
            .dashboard
            .panes
            .iter()
            .map(|(_, state)| state.unique_id())
            .collect();
        let eth = ticker_info("ETHUSDT");

        let _task = crate::app::layout_window::handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            modal::layout_manager::Message::CreateFromTemplate {
                template: WorkspaceTemplateId::FullWorkspace,
                name: "Full Workspace - ETH".to_string(),
                market: Some(eth),
            },
        );

        assert_eq!(workspace.layout_manager.layouts.len(), 2);
        let existing = workspace
            .layout_manager
            .get(existing_id)
            .expect("existing workspace");
        assert_eq!(existing.id.name, existing_name);
        assert_eq!(existing.market, existing_market);
        assert_eq!(existing.template_source, None);
        assert_eq!(existing.dashboard.panes.len(), existing_panes);
        assert_eq!(
            existing
                .dashboard
                .panes
                .iter()
                .map(|(_, state)| state.unique_id())
                .collect::<Vec<_>>(),
            existing_pane_ids
        );

        let new_id = workspace.layout_manager.layouts[1].id.unique;
        assert_ne!(new_id, existing_id);
        let new_layout = workspace
            .layout_manager
            .layouts
            .last()
            .expect("created workspace");
        assert_eq!(new_layout.id.name, "Full Workspace - ETH");
        assert_eq!(new_layout.market, Some(eth.ticker));
        assert_eq!(
            new_layout.template_source,
            Some(WorkspaceTemplateId::FullWorkspace)
        );
        assert_eq!(new_layout.dashboard.panes.len(), 8);
        assert_eq!(
            workspace
                .layout_manager
                .active_layout_id()
                .map(|id| id.unique),
            Some(new_id)
        );
        for (_, state) in new_layout.dashboard.panes.iter() {
            assert!(!existing_pane_ids.contains(&state.unique_id()));
        }
        let data_dashboard = data::Dashboard::from(&new_layout.dashboard);
        let mut followed = Vec::new();
        collect_workspace_stream_tickers(&data_dashboard.pane, &mut followed);
        assert!(!followed.is_empty());
        assert!(followed.iter().all(|ticker| *ticker == eth.ticker));
    }

    #[test]
    fn create_from_template_blank_creates_single_pane_workspace_with_market() {
        let (mut workspace, handles) = test_workspace(false);
        let window_state = test_window_state();
        let mut notifications = crate::notify::Notifications::new();
        let eth = ticker_info("ETHUSDT");
        let existing_id = workspace.layout_manager.layouts[0].id.unique;

        let _task = crate::app::layout_window::handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            modal::layout_manager::Message::CreateFromTemplate {
                template: WorkspaceTemplateId::Blank,
                name: "Blank Workspace - ETH".to_string(),
                market: Some(eth),
            },
        );
        assert_eq!(workspace.layout_manager.layouts.len(), 2);
        let blank_id = workspace.layout_manager.layouts[1].id.unique;
        assert_ne!(blank_id, existing_id);
        let blank = workspace
            .layout_manager
            .layouts
            .last()
            .expect("blank workspace");
        assert_eq!(blank.id.name, "Blank Workspace - ETH");
        assert_eq!(blank.market, Some(eth.ticker));
        assert_eq!(blank.template_source, Some(WorkspaceTemplateId::Blank));
        assert_eq!(blank.dashboard.layout_id(), blank_id);
        assert_eq!(blank.dashboard.panes.len(), 1);
        assert_eq!(blank.dashboard.workspace_market(), Some(eth));
        assert_eq!(
            workspace.active_workspace_market(window_state.main_window.id),
            Some(eth)
        );

        let _task = crate::app::layout_window::handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            modal::layout_manager::Message::CreateFromTemplate {
                template: WorkspaceTemplateId::Blank,
                name: "Blank Workspace - ETH".to_string(),
                market: None,
            },
        );
        let second = workspace
            .layout_manager
            .layouts
            .last()
            .expect("second blank workspace");
        assert_eq!(second.id.name, "Blank Workspace - ETH (2)");
        assert_eq!(second.market, None);
        assert_eq!(second.template_source, Some(WorkspaceTemplateId::Blank));
        assert_eq!(second.dashboard.panes.len(), 1);
        assert_eq!(second.dashboard.workspace_market(), None);
    }

    #[test]
    fn opening_and_switching_workspace_tabs_preserves_dashboard_panes_and_streams() {
        let (mut workspace, handles) = test_workspace(true);
        let window_state = test_window_state();
        let mut notifications = crate::notify::Notifications::new();
        let snapshot = |workspace: &crate::app::state::WorkspaceState| {
            workspace
                .layout_manager
                .layouts
                .iter()
                .map(|layout| {
                    let dashboard = &layout.dashboard;
                    (
                        layout.id.unique,
                        layout.id.name.clone(),
                        dashboard.panes.iter().count(),
                        dashboard.streams.depth_streams(None).len(),
                        dashboard.streams.kline_streams(None).len(),
                        dashboard.streams.combined_used().count(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let before = snapshot(&workspace);
        assert!(before.iter().any(|(_, _, panes, depth, kline, streams)| {
            *panes > 1 && (*depth > 0 || *kline > 0 || *streams > 0)
        }));

        let mut state = SettingsPageState::default();
        state.update(Message::OpenWorkspaces(WorkspacesTab::Templates));
        assert!(state.open);
        assert_eq!(state.category, SettingsCategory::WorkspacesLayouts);
        assert_eq!(state.workspaces_tab, WorkspacesTab::Templates);
        state.update(Message::SelectWorkspacesTab(WorkspacesTab::Saved));
        assert_eq!(state.workspaces_tab, WorkspacesTab::Saved);
        state.update(Message::SelectWorkspacesTab(WorkspacesTab::Templates));
        assert_eq!(state.workspaces_tab, WorkspacesTab::Templates);
        state.update(Message::SelectTemplate(
            WorkspaceTemplateId::ScalpingOrderFlow,
        ));
        state.update(Message::ToggleTemplateMarketPicker);
        assert!(state.template_gallery.market_picker_open);
        state.update(Message::OpenWorkspaces(WorkspacesTab::Saved));
        assert_eq!(state.workspaces_tab, WorkspacesTab::Saved);
        assert!(!state.template_gallery.market_picker_open);
        state.update(Message::Close);
        assert!(!state.open);

        let _task = crate::app::layout_window::handle_layouts(
            &window_state,
            &handles,
            &mut workspace,
            &mut notifications,
            modal::layout_manager::Message::BrowseTemplates,
        );
        assert_eq!(snapshot(&workspace), before);
    }
}
