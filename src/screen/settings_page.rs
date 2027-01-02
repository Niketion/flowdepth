//! First-class main-window Settings Page replacing the legacy Settings popover.

use crate::{
    Message as AppMessage,
    market_service::ConnectivityPhase,
    modal::{
        LayoutManager,
        audio::AudioStream,
        network_editor::NetworkEditor,
        pane::mini_tickers_list::{self, RowSelection},
    },
    screen::dashboard::tickers_table::TickersTable,
    style::{self, UiTokens, text_size},
};
use data::{
    config::theme::predefined_themes, layout::WorkspaceTemplateId, sidebar as sidebar_config,
};
use exchange::{SizeUnit, TickerInfo};
use iced::{
    Alignment, Element, Length, Theme, padding,
    widget::{button, column, container, responsive, row, rule, scrollable, text, text_input},
};
use std::time::{Duration, Instant};

mod appearance;
mod sections;
mod workspaces;

use appearance::appearance_sections;
#[allow(unused_imports)]
pub use appearance::{
    move_gallery_focus, theme_gallery_columns, theme_gallery_columns_for_window,
    theme_preview_swatches,
};
use sections::{
    about_sections, audio_sections, charts_sections, diagnostics_sections, general_sections,
    indicators_sections, market_data_sections, storage_sections,
};
use workspaces::workspaces_sections;
#[allow(unused_imports)]
pub use workspaces::{
    TemplateCardSpec, TemplateGalleryState, WORKSPACE_TEMPLATE_CATALOG, suggested_template_name,
    template_gallery_columns, template_short_name, template_spec,
};

const NAV_WIDTH: f32 = 240.0;
const CONTENT_MAX_WIDTH: f32 = 860.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
const CONTROL_HEIGHT: f32 = 30.0;
const CONTENT_OUTER_PADDING: f32 = 56.0;
const SECTION_CARD_PADDING: f32 = 32.0;
const MAX_WORKSPACE_NAME_CHARS: usize = 36;
const WORKSPACE_FEEDBACK_TTL: Duration = Duration::from_secs(4);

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
            Self::Appearance => "Choose the application theme and motion accessibility settings.",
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
                "motion",
                "animations",
                "animation",
                "reduced motion",
                "accessibility",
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

pub enum Action {
    ToggleFavorite(exchange::Ticker),
}

#[derive(Debug, Clone)]
pub struct WorkspaceFeedback {
    pub message: String,
    pub started_at: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct SettingsPageState {
    pub open: bool,
    pub category: SettingsCategory,
    pub search_query: String,
    pub focused_theme_index: Option<usize>,
    pub workspaces_tab: WorkspacesTab,
    pub template_gallery: TemplateGalleryState,
    pub update_animation_started_at: Option<Instant>,
    pub workspace_feedback: Option<WorkspaceFeedback>,
}

impl SettingsPageState {
    pub fn report_workspace_created(&mut self, message: impl Into<String>, now: Instant) {
        self.workspace_feedback = Some(WorkspaceFeedback {
            message: message.into(),
            started_at: now,
        });
        self.workspaces_tab = WorkspacesTab::Saved;
    }

    pub fn prune_workspace_feedback(&mut self, now: Instant) {
        if self.workspace_feedback.as_ref().is_some_and(|feedback| {
            now.saturating_duration_since(feedback.started_at) >= WORKSPACE_FEEDBACK_TTL
        }) {
            self.workspace_feedback = None;
        }
    }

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
                self.workspace_feedback = None;
                self.update_animation_started_at =
                    (self.category == SettingsCategory::About).then(Instant::now);
            }
            Message::OpenWorkspaces(tab) => {
                self.open = true;
                self.category = SettingsCategory::WorkspacesLayouts;
                self.workspaces_tab = tab;
                self.search_query.clear();
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
                self.workspace_feedback = None;
                self.update_animation_started_at = None;
            }
            Message::Close => {
                self.open = false;
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
                self.workspace_feedback = None;
                self.update_animation_started_at = None;
            }
            Message::SelectCategory(category) => {
                self.open = true;
                self.category = category;
                if category == SettingsCategory::WorkspacesLayouts {
                    self.workspaces_tab = WorkspacesTab::Saved;
                }
                self.focused_theme_index = None;
                self.template_gallery.market_picker_open = false;
                self.workspace_feedback = None;
                self.update_animation_started_at =
                    (category == SettingsCategory::About).then(Instant::now);
            }
            Message::SelectWorkspacesTab(tab) => {
                self.workspaces_tab = tab;
                if tab != WorkspacesTab::Templates {
                    self.template_gallery.market_picker_open = false;
                }
                self.workspace_feedback = None;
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
    pub motion: style::motion::MotionContext,
    pub os_reduced_motion: bool,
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
            motion: ctx.motion,
            os_reduced_motion: ctx.os_reduced_motion,
            network_restart_pending: ctx.network_restart_pending,
            active_streams: ctx.active_streams.clone(),
            update_state: ctx.update_state,
        };
        let content = content_column(&ctx, size.width);
        let key = ((ctx.state.category as u64) << 8) | ctx.state.workspaces_tab as u64;
        let reveal_ms = if ctx.state.category == SettingsCategory::WorkspacesLayouts {
            style::motion::DURATION_TOGGLE_MS
        } else {
            style::motion::DURATION_CATEGORY_MS
        };
        crate::widget::motion_reveal::reveal(
            content,
            key,
            Duration::from_millis(reveal_ms),
            false,
            ctx.motion,
        )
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
    let header = column![
        text(title.into())
            .size(text_size::SETTINGS_SECTION)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        text(description.into())
            .size(text_size::SMALL)
            .style(style::secondary_text)
            .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(12);
    section_card_with_header(header, rows)
}

pub(super) fn section_card_with_header<'a>(
    header: impl Into<Element<'a, AppMessage>>,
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
        column![header.into(), rows_column]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::presets::WorkspacePreset;
    use crate::modal;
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
                motion_preference: None,
                os_reduced_motion: false,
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
            main_window_height: 720.0,
            main_window_minimized: false,
            motion_clock: std::time::Instant::now(),
            closing_startup_window: None,
            #[cfg(target_os = "windows")]
            closing_main_window: false,
        }
    }

    struct WorkspacePaneTickers {
        is_comparison: bool,
        tickers: Vec<Ticker>,
    }

    fn stream_ticker(stream: &data::stream::PersistStreamKind) -> Ticker {
        match stream {
            data::stream::PersistStreamKind::Kline { ticker, .. }
            | data::stream::PersistStreamKind::Trades { ticker } => *ticker,
            data::stream::PersistStreamKind::Depth(depth)
            | data::stream::PersistStreamKind::DepthAndTrades(depth) => depth.ticker,
        }
    }

    fn collect_workspace_stream_tickers(pane: &data::Pane, out: &mut Vec<WorkspacePaneTickers>) {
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
                    out.push(WorkspacePaneTickers {
                        is_comparison: false,
                        tickers: stream_type.iter().map(stream_ticker).collect(),
                    });
                }
            }
            data::Pane::ComparisonChart {
                stream_type,
                settings,
                ..
            } => {
                if settings.market_source == MarketSource::Workspace {
                    out.push(WorkspacePaneTickers {
                        is_comparison: true,
                        tickers: stream_type.iter().map(stream_ticker).collect(),
                    });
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
                    out.push(WorkspacePaneTickers {
                        is_comparison: false,
                        tickers: vec![info.ticker],
                    });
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
            motion_preference: None,
            os_reduced_motion: false,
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
            motion: style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
            os_reduced_motion: false,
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
                motion: style::motion::MotionContext::new(
                    data::MotionPreference::Standard,
                    true,
                    std::time::Instant::now(),
                ),
                os_reduced_motion: false,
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
        let btc = ticker_info("BTCUSDT");
        let expected_secondary = crate::layout::presets::comparison_secondary_ticker(eth.ticker);
        assert_eq!(expected_secondary, Some(btc.ticker));
        let mut comparison_seen = 0usize;
        for pane in &followed {
            if pane.is_comparison {
                assert_eq!(pane.tickers, vec![eth.ticker, btc.ticker]);
                comparison_seen += 1;
            } else {
                assert!(!pane.tickers.is_empty());
                assert!(pane.tickers.iter().all(|ticker| *ticker == eth.ticker));
            }
        }
        assert_eq!(comparison_seen, 1);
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
