use super::tickers_table::{self, TickersTable};
use crate::{
    TooltipPosition,
    layout::SavedState,
    style::{self, UiTokens, radius, sizing, spacing},
};
use data::sidebar;

use iced::{
    Alignment, Border, Color, Element, Length, Subscription, Task, Theme, padding,
    widget::{Space, button, column, container, responsive, row, rule, space},
};
use rustc_hash::FxHashMap;

const RAIL_BUTTON_SIZE: f32 = 34.0;
const RAIL_ICON_SIZE: u16 = sizing::ICON_LG;
const RAIL_INDICATOR_WIDTH: f32 = 2.0;
const RAIL_INDICATOR_HEIGHT: f32 = 20.0;

fn rail_color(theme: &Theme, is_active: bool) -> Color {
    let tokens = UiTokens::from_theme(theme);
    if is_active {
        tokens.accent
    } else {
        tokens.text_secondary
    }
}

fn rail_tile<'a>(icon: style::icons::UiIcon, is_active: bool) -> Element<'a, Message> {
    let glyph = style::icons::ui_icon_styled(icon, RAIL_ICON_SIZE, move |theme| {
        rail_color(theme, is_active)
    });

    container(glyph)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

fn rail_button<'a>(
    icon: style::icons::UiIcon,
    is_active: bool,
    tooltip_label: &'a str,
    message: Message,
    tooltip_position: TooltipPosition,
    suppressed: bool,
) -> Element<'a, Message> {
    let button = button(rail_tile(icon, is_active))
        .width(Length::Fixed(RAIL_BUTTON_SIZE))
        .height(Length::Fixed(RAIL_BUTTON_SIZE))
        .padding(0)
        .style(move |theme, status| style::controls::nav_item_button(theme, status, is_active))
        .on_press(message);

    crate::widget::tooltip_suppressed(
        button,
        Some(tooltip_label),
        tooltip_position,
        std::time::Duration::ZERO,
        suppressed,
    )
}

fn rail_divider(theme: &Theme) -> iced::widget::rule::Style {
    iced::widget::rule::Style {
        color: UiTokens::from_theme(theme).divider,
        radius: iced::border::Radius::default(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

fn rail_item<'a>(control: Element<'a, Message>, is_active: bool) -> Element<'a, Message> {
    let indicator = container(
        Space::new()
            .width(Length::Fixed(RAIL_INDICATOR_WIDTH))
            .height(Length::Fixed(RAIL_INDICATOR_HEIGHT)),
    )
    .width(Length::Fixed(RAIL_INDICATOR_WIDTH))
    .height(Length::Fixed(RAIL_INDICATOR_HEIGHT))
    .style(move |theme: &Theme| container::Style {
        background: if is_active {
            Some(UiTokens::from_theme(theme).accent.into())
        } else {
            None
        },
        border: Border {
            radius: radius::XS.into(),
            ..Default::default()
        },
        ..Default::default()
    });

    row![
        indicator,
        container(control)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    ]
    .width(Length::Fill)
    .align_y(Alignment::Center)
    .into()
}

#[derive(Debug, Clone)]
pub enum Message {
    ToggleSidebarMenu(Option<sidebar::Menu>),
    ToggleSettingsPage,
    OpenWorkspaceManager,
    AddViewSelected(data::layout::pane::ContentKind),
    SetSidebarPosition(sidebar::Position),
    TickersTable(super::tickers_table::Message),
}

pub struct Sidebar {
    pub state: data::Sidebar,
    pub tickers_table: TickersTable,
}

pub enum Action {
    ToggleSettingsPage,
    OpenWorkspaceManager,
    AddViewSelected(data::layout::pane::ContentKind),
    TickerSelected(
        exchange::TickerInfo,
        Option<data::layout::pane::ContentKind>,
    ),
    ErrorOccurred(data::InternalError),
    MenuChanged(Option<sidebar::Menu>),
    MetadataUpdated,
}

impl Sidebar {
    pub fn new(
        state: &SavedState,
        handles: exchange::adapter::AdapterHandles,
    ) -> (Self, Task<Message>) {
        let metadata = data::MarketMetadata::with_cache_enabled(state.cache_market_metadata);

        let (tickers_table, initial_fetch) =
            if let Some(settings) = state.sidebar.tickers_table.as_ref() {
                TickersTable::new_with_settings(settings, handles.clone(), metadata)
            } else {
                TickersTable::new(handles, metadata)
            };

        (
            Self {
                state: state.sidebar.clone(),
                tickers_table,
            },
            initial_fetch.map(Message::TickersTable),
        )
    }

    pub fn update(&mut self, message: Message) -> (Task<Message>, Option<Action>) {
        match message {
            Message::ToggleSettingsPage => {
                self.close_overlays();
                return (Task::none(), Some(Action::ToggleSettingsPage));
            }
            Message::OpenWorkspaceManager => {
                self.close_overlays();
                return (Task::none(), Some(Action::OpenWorkspaceManager));
            }
            Message::ToggleSidebarMenu(menu) => {
                if menu.is_some() {
                    self.tickers_table.is_shown = false;
                }
                let new_menu = menu.filter(|&m| !self.is_menu_active(m));
                self.set_menu(new_menu);
                return (Task::none(), Some(Action::MenuChanged(new_menu)));
            }
            Message::AddViewSelected(kind) => {
                self.set_menu(None);
                return (Task::none(), Some(Action::AddViewSelected(kind)));
            }
            Message::SetSidebarPosition(position) => {
                self.state.position = position;
            }
            Message::TickersTable(msg) => {
                if matches!(msg, super::tickers_table::Message::ToggleTable) {
                    self.set_menu(None);
                }
                let action = self.tickers_table.update(msg);

                match action {
                    Some(tickers_table::Action::TickerSelected(ticker_info, content)) => {
                        return (
                            Task::none(),
                            Some(Action::TickerSelected(ticker_info, content)),
                        );
                    }
                    Some(tickers_table::Action::Fetch(task)) => {
                        return (task.map(Message::TickersTable), None);
                    }
                    Some(tickers_table::Action::ErrorOccurred(error)) => {
                        return (Task::none(), Some(Action::ErrorOccurred(error)));
                    }
                    Some(tickers_table::Action::FocusWidget(id)) => {
                        return (iced::widget::operation::focus(id), None);
                    }
                    Some(tickers_table::Action::MetadataUpdated(task)) => {
                        let task =
                            task.map_or(Task::none(), |task| task.map(Message::TickersTable));
                        return (task, Some(Action::MetadataUpdated));
                    }
                    None => {}
                }
            }
        }

        (Task::none(), None)
    }

    pub fn view(
        &self,
        audio_volume: Option<f32>,
        settings_page_open: bool,
        workspace_manager_active: bool,
    ) -> Element<'_, Message> {
        let state = &self.state;

        let tooltip_position = if state.position == sidebar::Position::Left {
            TooltipPosition::Right
        } else {
            TooltipPosition::Left
        };

        let is_table_open = self.tickers_table.is_shown;

        let nav_buttons = self.nav_buttons(
            is_table_open,
            audio_volume,
            tooltip_position,
            settings_page_open,
            workspace_manager_active,
        );

        let tickers_table = if is_table_open {
            column![responsive(move |size| self
                .tickers_table
                .view(size)
                .map(Message::TickersTable))]
            .width(200)
        } else {
            column![]
        };

        let nav_rail = container(nav_buttons)
            .width(Length::Fixed(sizing::NAV_RAIL_WIDTH))
            .height(Length::Fill)
            .padding(padding::top(spacing::SM).bottom(spacing::SM))
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                iced::widget::container::Style {
                    text_color: Some(tokens.text_primary),
                    background: Some(tokens.panel_bg.into()),
                    ..Default::default()
                }
            });

        let workspace_edge = rule::vertical(1.0).style(rail_divider);

        match state.position {
            sidebar::Position::Left => row![nav_rail, workspace_edge, tickers_table],
            sidebar::Position::Right => row![tickers_table, workspace_edge, nav_rail],
        }
        .spacing(0)
        .height(Length::Fill)
        .into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        self.tickers_table.subscription().map(Message::TickersTable)
    }

    fn nav_buttons(
        &self,
        is_table_open: bool,
        audio_volume: Option<f32>,
        tooltip_position: TooltipPosition,
        settings_page_open: bool,
        workspace_manager_active: bool,
    ) -> iced::widget::Column<'_, Message> {
        let settings_active = (settings_page_open && !workspace_manager_active)
            || self.is_menu_active(sidebar::Menu::Settings);
        let layout_active = workspace_manager_active || self.is_menu_active(sidebar::Menu::Layout);
        let add_view_active = self.is_menu_active(sidebar::Menu::AddView);
        let network_active = self.is_menu_active(sidebar::Menu::Network);
        let audio_active = self.is_menu_active(sidebar::Menu::Audio);
        let tooltip_suppressed = self.state.active_menu.is_some();

        let audio_icon = match audio_volume.unwrap_or(0.0) {
            v if v >= 40.0 => style::icons::UiIcon::VolumeOn,
            v if v > 0.0 => style::icons::UiIcon::VolumeLow,
            _ => style::icons::UiIcon::VolumeOff,
        };

        let ticker_search_button = rail_button(
            style::icons::UiIcon::Search,
            is_table_open,
            "Markets",
            Message::TickersTable(super::tickers_table::Message::ToggleTable),
            tooltip_position,
            tooltip_suppressed,
        );
        let add_view_button = rail_button(
            style::icons::UiIcon::Plus,
            add_view_active,
            "Add view (Ctrl+Shift+A)",
            Message::ToggleSidebarMenu(Some(sidebar::Menu::AddView)),
            tooltip_position,
            tooltip_suppressed,
        );
        let layout_button = rail_button(
            style::icons::UiIcon::Grid,
            layout_active,
            "Workspaces",
            Message::OpenWorkspaceManager,
            tooltip_position,
            tooltip_suppressed,
        );
        let network_button = rail_button(
            style::icons::UiIcon::Globe,
            network_active,
            "Network & feeds",
            Message::ToggleSidebarMenu(Some(sidebar::Menu::Network)),
            tooltip_position,
            tooltip_suppressed,
        );
        let audio_button = rail_button(
            audio_icon,
            audio_active,
            "Audio",
            Message::ToggleSidebarMenu(Some(sidebar::Menu::Audio)),
            tooltip_position,
            tooltip_suppressed,
        );
        let settings_button = rail_button(
            style::icons::UiIcon::Settings,
            settings_active,
            "Settings",
            Message::ToggleSettingsPage,
            tooltip_position,
            tooltip_suppressed,
        );

        column![
            rail_item(ticker_search_button, is_table_open),
            rail_item(add_view_button, add_view_active),
            rail_item(layout_button, layout_active),
            rail_item(network_button, network_active),
            rail_item(audio_button, audio_active),
            space::vertical(),
            rail_item(settings_button, settings_active),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(spacing::XS + 2.0)
    }

    pub fn close_overlays(&mut self) {
        self.set_menu(None);
        self.tickers_table.is_shown = false;
        self.tickers_table.expand_ticker_card = None;
    }

    pub fn hide_tickers_table(&mut self) -> bool {
        let table = &mut self.tickers_table;

        if table.expand_ticker_card.is_some() {
            table.expand_ticker_card = None;
            return true;
        } else if table.is_shown {
            table.is_shown = false;
            return true;
        }

        false
    }

    pub fn is_menu_active(&self, menu: sidebar::Menu) -> bool {
        self.state.active_menu == Some(menu)
    }

    pub fn active_menu(&self) -> Option<sidebar::Menu> {
        self.state.active_menu
    }

    pub fn position(&self) -> sidebar::Position {
        self.state.position
    }

    pub fn set_menu(&mut self, menu: Option<sidebar::Menu>) {
        self.state.active_menu = menu;
    }

    pub fn sync_tickers_table_settings(&mut self) {
        let settings = &self.tickers_table.settings();
        self.state.tickers_table = Some(settings.clone());
    }

    pub fn tickers_info(&self) -> &FxHashMap<exchange::Ticker, Option<exchange::TickerInfo>> {
        self.tickers_table.metadata.tickers()
    }

    pub fn ticker_info(&self, ticker: &exchange::Ticker) -> Option<exchange::TickerInfo> {
        self.tickers_info().get(ticker).copied().flatten()
    }

    pub fn cache_enabled(&self) -> bool {
        self.tickers_table.metadata.cache_enabled()
    }

    pub fn set_cache_enabled(&mut self, enabled: bool) {
        self.tickers_table.metadata.set_cache_enabled(enabled);
    }

    pub fn force_refresh_metadata(&mut self) -> Option<Task<Message>> {
        self.tickers_table
            .force_refresh_metadata()
            .map(|task| task.map(Message::TickersTable))
    }

    pub fn persist_metadata_cache(&self) {
        if self.tickers_table.metadata.cache_enabled() {
            self.tickers_table.metadata.save_to_file();
        }
    }

    pub fn last_metadata_update(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.tickers_table.last_metadata_update()
    }

    pub fn is_metadata_loading(&self) -> bool {
        self.tickers_table.is_metadata_loading()
    }

    pub fn metadata_loading_progress(&self) -> (usize, usize) {
        self.tickers_table.metadata_loading_progress()
    }
}
