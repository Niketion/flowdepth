use super::tickers_table::{self, TickersTable};
use crate::{
    TooltipPosition,
    layout::SavedState,
    style::{Icon, UiTokens, icon_text, radius, sizing, spacing, split_ruler},
    widget::button_with_tooltip,
};
use data::sidebar;

use iced::{
    Alignment, Border, Color, Element, Length, Subscription, Task, Theme, padding,
    widget::{Space, column, container, responsive, row, rule, space, svg},
};
use rustc_hash::FxHashMap;

const RAIL_BUTTON_SIZE: f32 = 30.0;
const RAIL_ICON_SIZE: u16 = sizing::ICON_MD;
const RAIL_PLUS_ICON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#ffffff" stroke-width="1.7" stroke-linecap="round"><path d="M8 3v10M3 8h10"/></svg>"##;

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

fn rail_plus(is_active: bool) -> svg::Svg<'static> {
    svg(svg::Handle::from_memory(RAIL_PLUS_ICON))
        .width(f32::from(RAIL_ICON_SIZE))
        .height(f32::from(RAIL_ICON_SIZE))
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(rail_color(theme, is_active)),
        })
}

fn rail_button_style(
    theme: &Theme,
    status: iced::widget::button::Status,
    is_active: bool,
) -> iced::widget::button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, text_color): (Option<iced::Background>, Color) = match status {
        iced::widget::button::Status::Disabled if is_active => (
            Some(tokens.accent_subtle.scale_alpha(0.55).into()),
            tokens.text_disabled,
        ),
        iced::widget::button::Status::Disabled => (None, tokens.text_disabled),
        iced::widget::button::Status::Pressed => (
            Some(tokens.accent_pressed.scale_alpha(0.35).into()),
            tokens.text_primary,
        ),
        iced::widget::button::Status::Hovered if is_active => {
            (Some(tokens.accent_subtle.into()), tokens.accent)
        }
        iced::widget::button::Status::Hovered => (
            Some(tokens.accent_subtle.scale_alpha(0.55).into()),
            tokens.text_primary,
        ),
        iced::widget::button::Status::Active if is_active => {
            (Some(tokens.accent_subtle.into()), tokens.accent)
        }
        iced::widget::button::Status::Active => (None, tokens.text_primary),
    };

    iced::widget::button::Style {
        text_color,
        background,
        border: Border {
            radius: radius::MD.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..Default::default()
    }
}

fn rail_item<'a>(
    control: impl Into<Element<'a, Message>>,
    is_active: bool,
) -> Element<'a, Message> {
    let indicator = container(
        Space::new()
            .width(Length::Fixed(2.0))
            .height(Length::Fixed(22.0)),
    )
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

    pub fn view(&self, audio_volume: Option<f32>) -> Element<'_, Message> {
        let state = &self.state;

        let tooltip_position = if state.position == sidebar::Position::Left {
            TooltipPosition::Right
        } else {
            TooltipPosition::Left
        };

        let is_table_open = self.tickers_table.is_shown;

        let nav_buttons = self.nav_buttons(is_table_open, audio_volume, tooltip_position);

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

        let workspace_edge = rule::vertical(1.0).style(split_ruler);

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
    ) -> iced::widget::Column<'_, Message> {
        let settings_active = self.is_menu_active(sidebar::Menu::Settings)
            || self.is_menu_active(sidebar::Menu::ThemeEditor);
        let settings_modal_button = button_with_tooltip(
            rail_icon(Icon::Cog, settings_active),
            Message::ToggleSidebarMenu(Some(sidebar::Menu::Settings)),
            Some("Settings"),
            tooltip_position,
            move |theme, status| rail_button_style(theme, status, settings_active),
        );

        let layout_active = self.is_menu_active(sidebar::Menu::Layout);
        let layout_modal_button = button_with_tooltip(
            rail_icon(Icon::Layout, layout_active),
            Message::ToggleSidebarMenu(Some(sidebar::Menu::Layout)),
            Some("Workspace layouts"),
            tooltip_position,
            move |theme, status| rail_button_style(theme, status, layout_active),
        );

        let ticker_search_button = button_with_tooltip(
            rail_icon(Icon::Search, is_table_open),
            Message::TickersTable(super::tickers_table::Message::ToggleTable),
            Some("Markets"),
            tooltip_position,
            move |theme, status| rail_button_style(theme, status, is_table_open),
        );

        let add_view_active = self.is_menu_active(sidebar::Menu::AddView);
        let add_view_button = button_with_tooltip(
            rail_plus(add_view_active),
            Message::ToggleSidebarMenu(Some(sidebar::Menu::AddView)),
            Some("Add view (Ctrl+Shift+A)"),
            tooltip_position,
            move |theme, status| rail_button_style(theme, status, add_view_active),
        );

        let audio_active = self.is_menu_active(sidebar::Menu::Audio);
        let audio_icon = match audio_volume.unwrap_or(0.0) {
            v if v >= 40.0 => Icon::SpeakerHigh,
            v if v > 0.0 => Icon::SpeakerLow,
            _ => Icon::SpeakerOff,
        };
        let audio_btn = button_with_tooltip(
            rail_icon(audio_icon, audio_active),
            Message::ToggleSidebarMenu(Some(sidebar::Menu::Audio)),
            Some("Audio"),
            tooltip_position,
            move |theme, status| rail_button_style(theme, status, audio_active),
        );

        column![
            rail_item(ticker_search_button, is_table_open),
            rail_item(add_view_button, add_view_active),
            rail_item(layout_modal_button, layout_active),
            space::vertical(),
            rail_item(audio_btn, audio_active),
            rail_item(settings_modal_button, settings_active),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(spacing::XS + 2.0)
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
