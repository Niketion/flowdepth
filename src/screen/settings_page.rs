//! First-class main-window Settings Page replacing the legacy Settings popover.

use std::borrow::Cow;

use crate::{
    Message as AppMessage,
    market_service::ConnectivityPhase,
    screen::dashboard::sidebar,
    style::{self, UiTokens, text_size},
    version,
    widget::pick_list,
};
use data::{
    config::{
        MAX_SCALE, MIN_SCALE,
        theme::{default_theme, legacy_flowsurface_theme},
    },
    sidebar as sidebar_config,
};
use iced::{
    Alignment, Element, Length, Theme, padding,
    widget::{button, column, container, row, rule, scrollable, text, text_input, toggler},
};

const NAV_WIDTH: f32 = 240.0;
const CONTENT_MAX_WIDTH: f32 = 820.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
const CONTROL_HEIGHT: f32 = 30.0;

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
            Self::Appearance => "Theme selection and visual customization.",
            Self::WorkspacesLayouts => "Manage saved layouts, presets, and startup workspaces.",
            Self::MarketDataConnections => {
                "Network proxy, market-data server, and trade fetch mode."
            }
            Self::ChartsOrderFlow => "Defaults for chart panes, footprint, ladder, and tape.",
            Self::IndicatorsAnalytics => "Indicator palette, GEX analytics, and study defaults.",
            Self::AudioNotifications => "Alert sounds, volume routing, and feed notifications.",
            Self::StorageCache => "Ticker metadata cache, market-data cache, and data folder.",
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
                "theme editor",
                "colors",
                "palette",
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
                "startup layout",
            ],
            Self::MarketDataConnections => &[
                "market data",
                "connections",
                "network",
                "proxy",
                "server",
                "url",
                "trade fetch mode",
                "feeds",
            ],
            Self::ChartsOrderFlow => &[
                "charts",
                "order flow",
                "orderflow",
                "footprint",
                "ladder",
                "time and sales",
                "tape",
                "candles",
                "panes",
            ],
            Self::IndicatorsAnalytics => &[
                "indicators",
                "analytics",
                "indicator palette",
                "gex",
                "gamma",
                "studies",
            ],
            Self::AudioNotifications => &[
                "audio",
                "notifications",
                "sound",
                "volume",
                "alerts",
                "alert routing",
            ],
            Self::StorageCache => &[
                "storage",
                "cache",
                "ticker metadata",
                "metadata cache",
                "refresh now",
                "last updated",
                "data folder",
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
}

pub fn filtered_categories(query: &str) -> Vec<SettingsCategory> {
    SettingsCategory::ALL
        .into_iter()
        .filter(|category| category.matches_query(query))
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct SettingsPageState {
    pub open: bool,
    pub category: SettingsCategory,
    pub search_query: String,
}

impl SettingsPageState {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Open(category) => {
                self.open = true;
                if let Some(category) = category {
                    self.category = category;
                }
                self.search_query.clear();
            }
            Message::Close => self.open = false,
            Message::SelectCategory(category) => {
                self.open = true;
                self.category = category;
            }
            Message::SearchChanged(query) => self.search_query = query,
        }
    }

    pub fn filtered_categories(&self) -> Vec<SettingsCategory> {
        filtered_categories(&self.search_query)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Open(Option<SettingsCategory>),
    Close,
    SelectCategory(SettingsCategory),
    SearchChanged(String),
}

pub struct SettingsPageContext<'a> {
    pub state: &'a SettingsPageState,
    pub current_theme: &'a Theme,
    pub custom_theme: Option<&'a Theme>,
    pub timezone: data::UserTimezone,
    pub ui_scale_factor: data::ScaleFactor,
    pub sidebar_position: sidebar_config::Position,
    pub cache_enabled: bool,
    pub metadata_loading: bool,
    pub metadata_last_update: Option<chrono::DateTime<chrono::Utc>>,
    pub debug_terminal_enabled: bool,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
    pub offline_reason: Option<&'a str>,
    pub audio_volume: Option<f32>,
    pub active_layout_name: &'a str,
    pub layout_count: usize,
    pub pane_count: usize,
    pub network_proxy_configured: bool,
    pub network_server_configured: bool,
    pub network_restart_pending: bool,
}

pub fn view<'a>(ctx: SettingsPageContext<'a>) -> Element<'a, AppMessage> {
    let nav = navigation_column(&ctx);
    let content = content_column(&ctx);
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
        row![
            back_icon,
            text("Back to Workspace")
                .size(text_size::BODY)
                .font(style::UI_FONT_MEDIUM)
        ]
        .spacing(8)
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

fn content_column<'a>(ctx: &SettingsPageContext<'a>) -> Element<'a, AppMessage> {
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

    let mut content = column![header, divider].spacing(18).width(Length::Fill);
    for section in category_sections(ctx) {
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

fn standard_button<'a>(
    label: impl Into<String>,
    icon: Option<style::icons::UiIcon>,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    let mut content = row![].spacing(6).align_y(Alignment::Center);
    if let Some(icon) = icon {
        content = content.push(style::icons::ui_icon_styled(icon, 14, |theme| {
            UiTokens::from_theme(theme).text_primary
        }));
    }
    content = content.push(
        text(label.into())
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM),
    );
    let mut control = button(content)
        .height(Length::Fixed(CONTROL_HEIGHT))
        .padding(padding::left(10.0).right(10.0))
        .style(style::controls::standard_button);
    if let Some(message) = on_press {
        control = control.on_press(message);
    }
    control.into()
}

fn danger_button<'a>(label: impl Into<String>, message: AppMessage) -> Element<'a, AppMessage> {
    button(
        text(label.into())
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM),
    )
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(padding::left(10.0).right(10.0))
    .style(style::controls::danger_button)
    .on_press(message)
    .into()
}

fn category_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    match ctx.state.category {
        SettingsCategory::General => general_sections(ctx),
        SettingsCategory::Appearance => appearance_sections(ctx),
        SettingsCategory::WorkspacesLayouts => workspaces_sections(ctx),
        SettingsCategory::MarketDataConnections => market_data_sections(ctx),
        SettingsCategory::ChartsOrderFlow => charts_sections(ctx),
        SettingsCategory::IndicatorsAnalytics => indicators_sections(ctx),
        SettingsCategory::AudioNotifications => audio_sections(ctx),
        SettingsCategory::StorageCache => storage_sections(ctx),
        SettingsCategory::Diagnostics => diagnostics_sections(ctx),
        SettingsCategory::About => about_sections(),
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
    let mut decrease = button(
        text("-")
            .size(text_size::SECTION)
            .font(style::UI_FONT_MEDIUM),
    )
    .width(Length::Fixed(CONTROL_HEIGHT))
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(0)
    .style(style::controls::standard_button);
    if decrease_enabled {
        decrease = decrease.on_press(AppMessage::ScaleFactorChanged((scale_value - 0.1).into()));
    }
    let mut increase = button(
        text("+")
            .size(text_size::SECTION)
            .font(style::UI_FONT_MEDIUM),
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

fn appearance_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let mut themes: Vec<Theme> = Theme::ALL.to_vec();
    themes.push(Theme::Custom(default_theme().into()));
    themes.push(Theme::Custom(legacy_flowsurface_theme().into()));
    if let Some(custom_theme) = ctx.custom_theme {
        themes.push(custom_theme.clone());
    }
    let theme_picker = pick_list(
        themes,
        Some(ctx.current_theme.clone()),
        AppMessage::ThemeSelected,
    );
    let theme_editor = standard_button(
        "Open Theme Editor",
        Some(style::icons::UiIcon::Palette),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::ThemeEditor),
        ))),
    );

    vec![
        section_card(
            "Theme",
            "Choose the application theme and customize individual components.",
            vec![
                setting_row(
                    "Active theme",
                    "Applies to every pane and shell surface.",
                    theme_picker,
                ),
                setting_row(
                    "Theme editor",
                    "Open the full theme editor for detailed color controls.",
                    theme_editor,
                ),
            ],
        ),
        section_card(
            "Appearance status",
            "Current visual configuration for the workspace.",
            vec![setting_row(
                "Current theme",
                "The theme applied to all windows.",
                value_text(ctx.current_theme.to_string()),
            )],
        ),
    ]
}

fn workspaces_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_manager = standard_button(
        "Open Layout Manager",
        Some(style::icons::UiIcon::Grid),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::Layout),
        ))),
    );
    vec![section_card(
        "Workspaces & layouts",
        "Manage saved layouts, presets, and startup workspaces. Full layout management stays in the layout manager.",
        vec![
            setting_row(
                "Active layout",
                "The workspace currently shown in this window.",
                value_text(ctx.active_layout_name),
            ),
            setting_row(
                "Saved layouts",
                "Layouts available in the layout manager.",
                value_text(ctx.layout_count.to_string()),
            ),
            setting_row(
                "Layout manager",
                "Create, clone, export, or switch workspaces.",
                open_manager,
            ),
        ],
    )]
}

fn market_data_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_network = standard_button(
        "Open Network & Feeds",
        Some(style::icons::UiIcon::Globe),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::Network),
        ))),
    );
    let proxy_status = if ctx.network_proxy_configured {
        "Configured"
    } else {
        "Direct connection"
    };
    let server_status = if ctx.network_server_configured {
        "Configured"
    } else {
        "Exchange APIs only"
    };
    let restart_status = if ctx.network_restart_pending {
        "Restart required"
    } else {
        "In sync"
    };
    vec![section_card(
        "Network & market data",
        "Proxy, market-data server, and trade fetch settings are applied on restart. The full network editor remains available from the network panel.",
        vec![
            setting_row(
                "Proxy",
                "Outbound HTTP and WebSocket proxy configuration.",
                value_text(proxy_status),
            ),
            setting_row(
                "Market-data server",
                "Remote market-data server endpoint.",
                value_text(server_status),
            ),
            setting_row(
                "Restart state",
                "Whether saved network changes need a restart.",
                value_text(restart_status),
            ),
            setting_row(
                "Network editor",
                "Configure proxy, server URL, authentication, and trade fetch mode.",
                open_network,
            ),
        ],
    )]
}

fn charts_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_add_view = standard_button(
        "Open Add View",
        Some(style::icons::UiIcon::Plus),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::AddView),
        ))),
    );
    vec![section_card(
        "Charts & order flow",
        "Chart, footprint, ladder, and tape options live with each pane. This page previews the active workspace and will host global defaults in the next update.",
        vec![
            setting_row(
                "Active layout",
                "The workspace currently shown in this window.",
                value_text(ctx.active_layout_name),
            ),
            setting_row(
                "Open panes",
                "Panes in the active dashboard.",
                value_text(ctx.pane_count.to_string()),
            ),
            setting_row(
                "Add view",
                "Open the view picker to add or replace a pane.",
                open_add_view,
            ),
        ],
    )]
}

fn indicators_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_palette = standard_button(
        "Open Command Palette",
        Some(style::icons::UiIcon::Search),
        Some(AppMessage::CommandPalette(
            crate::modal::command_palette::Message::Toggle,
        )),
    );
    vec![section_card(
        "Indicators & analytics",
        "Indicator settings and GEX analytics are configured from each chart pane. Use the command palette to find indicator and pane commands.",
        vec![
            setting_row(
                "Active layout",
                "The workspace currently shown in this window.",
                value_text(ctx.active_layout_name),
            ),
            setting_row(
                "Open panes",
                "Panes in the active dashboard.",
                value_text(ctx.pane_count.to_string()),
            ),
            setting_row(
                "Indicator editor",
                "Open the command palette to jump to indicator commands.",
                open_palette,
            ),
        ],
    )]
}

fn audio_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_audio = standard_button(
        "Open Audio Controls",
        Some(style::icons::UiIcon::VolumeOn),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::Audio),
        ))),
    );
    let audio_status = ctx.audio_volume.map_or_else(
        || "Unavailable".to_string(),
        |volume| format!("{volume:.0}%"),
    );
    vec![section_card(
        "Audio & notifications",
        "Audio alerts and route controls are managed in the audio panel. Global alert defaults will be embedded here in the next update.",
        vec![
            setting_row(
                "Audio output",
                "Current playback volume.",
                value_text(audio_status),
            ),
            setting_row(
                "Audio controls",
                "Configure stream volume, mute, and alert routing.",
                open_audio,
            ),
        ],
    )]
}

fn storage_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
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
    let open_folder = standard_button(
        "Open Data Folder",
        Some(style::icons::UiIcon::Folder),
        Some(AppMessage::DataFolderRequested),
    );
    let invalidate = danger_button(
        "Invalidate Market-Data Cache",
        AppMessage::ToggleDialogModal(Some(
            crate::screen::ConfirmDialog::new(
                "This deletes all cached market data and restarts indicator analysis. Continue?"
                    .to_string(),
                Box::new(AppMessage::InvalidateMarketDataCache),
            )
            .with_confirm_btn_text("Invalidate cache".to_string()),
        )),
    );

    vec![
        section_card(
            "Ticker metadata cache",
            "Cache ticker metadata locally to speed up startup and symbol resolution.",
            vec![
                setting_row(
                    "Cache ticker metadata",
                    "Store ticker metadata on disk between sessions.",
                    cache_toggle,
                ),
                setting_row("Refresh now", last_updated, refresh),
            ],
        ),
        section_card(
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
        ),
    ]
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
    let phase_badge: Element<'a, AppMessage> = container(
        text(phase_label)
            .size(text_size::SMALL)
            .font(style::UI_FONT_MEDIUM),
    )
    .padding(padding::top(2.0).bottom(2.0).left(8.0).right(8.0))
    .style(move |theme: &Theme| style::controls::badge(theme, phase_tone))
    .into();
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

fn about_sections<'a>() -> Vec<Element<'a, AppMessage>> {
    let (version_label, commit_label) = version::app_build_version_parts();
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
    let commit: Element<'a, AppMessage> = match (commit_label, version::build_commit_url()) {
        (Some(label), Some(url)) => {
            button(text(label).size(text_size::SMALL).font(style::AZERET_MONO))
                .padding(0)
                .style(style::button::text_link_secondary)
                .on_press(AppMessage::OpenUrlRequested(Cow::Owned(url)))
                .into()
        }
        _ => value_text("Release build"),
    };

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

    #[test]
    fn category_search_filters_by_title_subtitle_and_setting_names() {
        assert_eq!(filtered_categories("").len(), SettingsCategory::ALL.len());
        assert!(filtered_categories("cache").contains(&SettingsCategory::StorageCache));
        assert!(filtered_categories("debug terminal").contains(&SettingsCategory::Diagnostics));
        assert!(filtered_categories("theme").contains(&SettingsCategory::Appearance));
        assert!(filtered_categories("github").contains(&SettingsCategory::About));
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
}
