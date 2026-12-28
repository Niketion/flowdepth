use super::tickers_table::{self, TickersTable};
use crate::{
    TooltipPosition,
    layout::SavedState,
    style::{Icon, UiTokens, icon_text, radius, sizing, spacing},
    widget::button_with_tooltip,
};
use data::sidebar;

use iced::{
    Alignment, Border, Color, Element, Length, Subscription, Task, Theme,
    widget::responsive,
    widget::{button, column, container, row, space, text, tooltip},
};
use rustc_hash::FxHashMap;

const RAIL_BUTTON_SIZE: f32 = 28.0;
const RAIL_ICON_SIZE: u16 = sizing::ICON_MD;

fn rail_color(theme: &Theme, is_active: bool) -> Color {
    let tokens = UiTokens::from_theme(theme);
    if is_active {
        tokens.accent
    } else {
        tokens.text_secondary
    }
}

fn rail_icon<'a>(icon: Icon, is_active: bool) -> iced::widget::Text<'a, Theme, iced::Renderer> {
    icon_text(icon, RAIL_ICON_SIZE)
        .width(RAIL_BUTTON_SIZE)
        .height(RAIL_BUTTON_SIZE)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(rail_color(theme, is_active)),
        })
}

fn rail_plus<'a>(is_active: bool) -> iced::widget::Text<'a, Theme, iced::Renderer> {
    text("+")
        .size(20)
        .width(RAIL_BUTTON_SIZE)
        .height(RAIL_BUTTON_SIZE)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(rail_color(theme, is_active)),
        })
}

fn rail_button_style(
    theme: &Theme,
    status: iced::widget::button::Status,
    is_active: bool,
) -> iced::widget::button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, text_color): (Option<iced::Background>, Color, Color) =
        match status {
            iced::widget::button::Status::Disabled if is_active => (
                Some(tokens.accent_subtle.scale_alpha(0.55).into()),
                tokens.accent.scale_alpha(0.65),
                tokens.text_disabled,
            ),
            iced::widget::button::Status::Disabled => {
                (None, Color::TRANSPARENT, tokens.text_disabled)
            }
            iced::widget::button::Status::Pressed => (
                Some(tokens.accent_pressed.scale_alpha(0.35).into()),
                tokens.accent,
                tokens.text_primary,
            ),
            iced::widget::button::Status::Hovered if is_active => (
                Some(tokens.accent_subtle.into()),
                tokens.accent,
                tokens.accent,
            ),
            iced::widget::button::Status::Hovered => (
                Some(tokens.accent_subtle.scale_alpha(0.7).into()),
                tokens.border_default,
                tokens.text_primary,
            ),
            iced::widget::button::Status::Active if is_active => (
                Some(tokens.accent_subtle.into()),
                tokens.accent,
                tokens.accent,
            ),
            iced::widget::button::Status::Active => (None, Color::TRANSPARENT, tokens.text_primary),
        };

    iced::widget::button::Style {
        text_color,
        background,
        border: Border {
            radius: radius::MD.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    ToggleSidebarMenu(Option<sidebar::Menu>),
    AddViewSelected(data::layout::pane::ContentKind),
    SetSidebarPosition(sidebar::Position),
    TickersTable(super::tickers_table::Message),
}

pub struct Sidebar {
    pub state: data::Sidebar,
    pub tickers_table: TickersTable,
}

pub enum Action {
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
        connectivity: crate::market_service::ConnectivityPhase,
        connected_count: usize,
        expected_count: usize,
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
            connectivity,
            connected_count,
            expected_count,
            tooltip_position,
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
            .padding(spacing::XS)
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                iced::widget::container::Style {
                    text_color: Some(tokens.text_primary),
                    background: Some(tokens.panel_bg.into()),
                    border: Border {
                        width: 1.0,
                        color: tokens.border_subtle,
                        radius: radius::MD.into(),
                    },
                    ..Default::default()
                }
            });

        match state.position {
            sidebar::Position::Left => row![nav_rail, tickers_table],
            sidebar::Position::Right => row![tickers_table, nav_rail],
        }
        .spacing(if is_table_open { spacing::SM } else { 0.0 })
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
        connectivity: crate::market_service::ConnectivityPhase,
        connected_count: usize,
        expected_count: usize,
        tooltip_position: TooltipPosition,
    ) -> iced::widget::Column<'_, Message> {
        let settings_modal_button = {
            let is_active = self.is_menu_active(sidebar::Menu::Settings)
                || self.is_menu_active(sidebar::Menu::ThemeEditor);

            button_with_tooltip(
                rail_icon(Icon::Cog, is_active),
                Message::ToggleSidebarMenu(Some(sidebar::Menu::Settings)),
                Some("Settings"),
                tooltip_position,
                move |theme, status| rail_button_style(theme, status, is_active),
            )
        };

        let layout_modal_button = {
            let is_active = self.is_menu_active(sidebar::Menu::Layout);

            button_with_tooltip(
                rail_icon(Icon::Layout, is_active),
                Message::ToggleSidebarMenu(Some(sidebar::Menu::Layout)),
                Some("Workspace layouts"),
                tooltip_position,
                move |theme, status| rail_button_style(theme, status, is_active),
            )
        };

        let ticker_search_button = {
            button_with_tooltip(
                rail_icon(Icon::Search, is_table_open),
                Message::TickersTable(super::tickers_table::Message::ToggleTable),
                Some("Markets (Ctrl+K)"),
                tooltip_position,
                move |theme, status| rail_button_style(theme, status, is_table_open),
            )
        };

        let add_view_button = {
            let is_active = self.is_menu_active(sidebar::Menu::AddView);
            button_with_tooltip(
                rail_plus(is_active),
                Message::ToggleSidebarMenu(Some(sidebar::Menu::AddView)),
                Some("Add view (Ctrl+Shift+A)"),
                tooltip_position,
                move |theme, status| rail_button_style(theme, status, is_active),
            )
        };

        let audio_btn = {
            let is_active = self.is_menu_active(sidebar::Menu::Audio);

            let icon = match audio_volume.unwrap_or(0.0) {
                v if v >= 40.0 => Icon::SpeakerHigh,
                v if v > 0.0 => Icon::SpeakerLow,
                _ => Icon::SpeakerOff,
            };

            button_with_tooltip(
                rail_icon(icon, is_active),
                Message::ToggleSidebarMenu(Some(sidebar::Menu::Audio)),
                Some("Audio"),
                tooltip_position,
                move |theme, status| rail_button_style(theme, status, is_active),
            )
        };

        let connection_btn: Element<'_, Message> = {
            let is_active = self.is_menu_active(sidebar::Menu::Network);
            let state = match connectivity {
                crate::market_service::ConnectivityPhase::Online => "Online",
                crate::market_service::ConnectivityPhase::Connecting => "Connecting",
                crate::market_service::ConnectivityPhase::Offline => "Offline",
            };
            let label: iced::widget::Text<'_, Theme, iced::Renderer> = text("●")
                .size(14)
                .width(RAIL_BUTTON_SIZE)
                .height(RAIL_BUTTON_SIZE)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |theme: &Theme| iced::widget::text::Style {
                    color: Some(match connectivity {
                        crate::market_service::ConnectivityPhase::Online => {
                            UiTokens::from_theme(theme).positive
                        }
                        crate::market_service::ConnectivityPhase::Connecting => {
                            UiTokens::from_theme(theme).highlight
                        }
                        crate::market_service::ConnectivityPhase::Offline => {
                            UiTokens::from_theme(theme).negative
                        }
                    }),
                });
            let btn = button(label)
                .on_press(Message::ToggleSidebarMenu(Some(sidebar::Menu::Network)))
                .style(move |theme, status| rail_button_style(theme, status, is_active));
            let details = if expected_count > 0 {
                format!("Network: {state} ({connected_count}/{expected_count})")
            } else {
                format!("Network: {state}")
            };
            tooltip(
                btn,
                container(text(details))
                    .style(crate::style::tooltip)
                    .padding(8),
                tooltip_position,
            )
            .into()
        };

        column![
            ticker_search_button,
            add_view_button,
            layout_modal_button,
            space::vertical(),
            audio_btn,
            connection_btn,
            settings_modal_button,
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(spacing::XS)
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
